//! The Shadow runner (runner wave R1): the runtime process's one bounded,
//! restartable tick loop over the finished parts — common truth
//! ([`RuntimeComposition`]), the completed-bar history ([`BarStore`]), the
//! candidate scan ([`ScanRuntime`]), entry planning ([`plan`]) and position
//! management ([`ManageRuntime`]) — and the only module of the decision side
//! that talks to [`HostService`] (`WAVE2_CONTRACT` §4). Shadow only: no broker
//! write, no live mode, no environment or kill change; every order is a plan
//! the host reserves and hands to execd.
//!
//! # Boot ([`Runner::boot`])
//!
//! 1. The active set is `HostService::active_set` under
//!    [`crate::packages::context`], the context the packages were registered
//!    under; revision 0 with no member = nothing deployed, loaded idle.
//! 2. The [`BarStore`] takes the boot calendar of every account's market and,
//!    for every `OHLCV.<TF>` the active packages declare, the deepest
//!    `warmup_bars` they declare as its capacity (a timeframe the capability
//!    registry already pins more for keeps the larger number). Past sessions'
//!    `S1` partitions ([`RunnerConfig::history`]) are replayed through a
//!    scratch composition with the same bar lanes, and the bars it drains go
//!    into the store — history only, never common truth. The provider's
//!    `D1`/`W1` history is the [`DailyBackfill`]'s (`lake_daily.rs`), admitted
//!    as knowable at the boot's instant: every boot is a first boot — runtime
//!    generation 29 keeps no journal of what an earlier runner held (FIX-1025
//!    B2). A market whose history the lake restated (`lake_daily.rs`
//!    `LakeDailyBackfill::backfill_as_of`) is reported
//!    ([`Runner::restated_daily`]); its daily feed, like every other, starts
//!    from its first fact.
//! 3. Common truth is built with the declared bar lanes, the weekly roll-up
//!    and the derived facts ([`Derivations`]), the derivation over it
//!    (`derive.rs`), and the sources: the lake feeds, the tails
//!    ([`TailFeed`]), the daily feeds ([`DailyFeed`]) and the named ones, each
//!    daily feed also pinning the preceding month's partition when it exists
//!    and is not already the active fallback. That source has its own
//!    provenance and cursor (`daily:HISTORY:<market>:<partition>`); it retains
//!    the recorded clocks, never manufactures a healthy recovery result, and
//!    stays pinned while the active feed follows commits and month rollovers.
//!    All daily sources are caught up to the boot's instant before a tick
//!    decides; at most two partitions per market are opened, not the full
//!    backfill range. **Today's tape** is taken from the lake before the
//!    first tick (`Runner::seed_today`): every tail is read at the boot
//!    instant, the tape a market's lanes are built from
//!    ([`LaneDeclaration::sources`]) applied whole and the other tape's newest
//!    row per instrument, in receipt order at their receipt instants since the
//!    start of today (local midnight in each account's and tail's market, the
//!    earliest of them), drained through the tick's own loop (bar store,
//!    derivation, derived facts), deciding nothing: the decisions are in the
//!    stored rows. The tails then emit only rows received after the boot, and
//!    the past sessions' minutes are the lake's minute history
//!    (`lake_intraday.rs`), behind what the seed filled.
//! 4. [`ScanRuntime::restore`] and [`ManageRuntime::restore`] over
//!    `HostService::runner_state`; the engine sequence cursor is its
//!    `issued_seq`, the tick number its `last_tick_seq`, the execution cursor
//!    its `runner_cursor` row (the lowest applied cursor of the position rows
//!    when no commit ever moved it). A candidate left `TRIGGERED` without its
//!    intent registered goes back to `WATCH` (`WAVE2_CONTRACT` §6), committed
//!    with the first tick.
//! 5. `HostService::note_state_recovered`.
//! 6. **The boot's views.** Steps 2–3 decide nothing: the facts they applied
//!    and derived — a daily breakout among them — sit in common truth, and
//!    until an instrument's next fact no view of it reaches the decision side
//!    (the next daily bar is the next session's; the prints follow the HOT
//!    demand the candidates make). So the first tick that decides also hands
//!    the decision inputs and the scan common truth's view, at the tick's
//!    instant, of every instrument a view has shown since the boot that the
//!    tick's own views do not carry and that has no open candidate of a deployed member's version
//!    — a candidate of a version held `NO_NEW` beside its re-versioned member keeps nothing from
//!    the new version's discovery (2026-10-28, install 20261028g)
//!    ([`TickReport::boot_views`]); management never sees them. What an
//!    uninterrupted runner signalled already is not signalled again — the
//!    discovery planner reads what was signalled back from the candidate
//!    registry the runner persists — so a restart decides what the
//!    uninterrupted runner decided, and a boot that holds a live detection no
//!    runner signalled (a first boot, a runner that was down) signals it now.
//!    **A boot's daily feeds** (step 3) hold daily facts the
//!    boot publishes through the ticks, at most one tick's budget at a time:
//!    until it has delivered every fact that was due at the boot's instant,
//!    common truth lacks what the boot itself knows (the daily lane serves
//!    nothing while only the month's older, stale bars are in), so no tick
//!    decides — no decision input, no scan step, no planner batch
//!    ([`TickReport::catching_up`]); inputs, management and the commit run as
//!    at any tick. The first tick that decides then takes, besides the boot's
//!    views above, the view at its instant of every instrument whose views
//!    reached no decision while the feed caught up, an open candidate's
//!    included. 2026-09-29: every boot restated both daily feeds (KR 47,690
//!    facts, US 2,678, 1,024 a tick) and the first tick decided the restored
//!    US candidates on views without `OHLCV.D1`/`W1` — a `DATA_NOT_READY`
//!    row at each boot, `ENTRY_NOT_TRIGGERED` two seconds later.
//!
//! The daily facts a boot derives are served at once: a derived route's lane
//! is proven by its first clean fact (`truth.rs` `with_derived_facts`), not by
//! the provider streak a fact published once per daily bar cannot meet.
//!
//! # One tick ([`Runner::tick`])
//!
//! Bounded: at most [`TickBudget::inputs`] market inputs, one execution page
//! of [`EXECUTION_PAGE`] events, one planner batch per account, one commit.
//! Every host read of a tick and its commit are taken at the tick's one
//! instant, with no intake between them.
//!
//! 1. **Inputs.** The daily feeds probed for a newer generation (at most once
//!    per [`DAILY_PROBE_NS`]) and the tails' partitions read for what the
//!    collector committed since (at most once per `lake_tail::TAIL_PROBE_NS`;
//!    a partition that cannot be read is reported, `TAIL_FEED_NOT_READ`, and
//!    the tick goes on); the backlog a full queue handed back first, then
//!    every source's next input due at `now` in availability order (the
//!    recorded ingest instant, then the source name), then — once every
//!    source is drained to `now` — each market's `SessionClose` due from the
//!    calendar.
//! 2. Each input is applied to common truth.
//! 3. When anything was applied: `drain`, and each view in delivery order
//!    observed into the bar store and handed to the derivation, whose facts
//!    are published into common truth and drained in turn, until a drain
//!    yields no view.
//! 4. One capital view and the open lots of every account; the execution
//!    events after the cursor → `manage.on_execution`, per account. An
//!    entry's first fill moves its candidate to `ACTIVE`, an entry that ended
//!    unfilled back to `WATCH`.
//! 5. Management of the lots already open: `manage.on_disclosure` first (each
//!    open lot with its instrument's disclosure input — the admissible
//!    `acc_inputs.v1` snapshot, the poll, the US SEC receipts, `disclosure.rs`
//!    `disclosure_source`; the exit machine leaves on a §7-1 ⑤ adverse filing
//!    usable since its entry), then
//!    `manage.on_bar` (each instrument's
//!    last view, with the exit forecast's `ForecastContext` — the KR manage
//!    regime over the market benchmark's daily bars, read once per tick, and
//!    the instrument's §3-3 sector strength; `forecast_inputs.rs`),
//!    `on_mark` (every `S1` print of an instrument holding a lot),
//!    `on_close_confirm` (in the KR closing-auction window and its VI span,
//!    and from the US judgement instant — the regular session's completion
//!    less five minutes — to the completion, each holding's latest print
//!    from common truth, `on_close_unprinted` for one without — `STRATEGY.md`
//!    §7-1 ③ and §4-1's `X`),
//!    `on_clock` (every market, every tick), `on_kill` (every account, every
//!    tick, with the switch as the capital view states it) and `on_protect`
//!    (every unresolved human protective handoff, every tick) — before any
//!    decision about new risk, so exits never wait behind entries, the outbox
//!    included.
//! 6. The decision inputs due now ([`DecisionInputs`]) are applied to the
//!    scan, then `scan.on_timer` and `scan.on_views` — over the tick's views
//!    and, at the first tick that decides after a boot, the boot's ("Boot"
//!    step 6). Skipped, like step 7, while a daily feed still holds facts
//!    due at the boot ("Boot" step 6).
//! 7. One planner batch per account over the scan's triggers, its
//!    `frame_budget` the outbox room less the frames steps 4 and 5 produced;
//!    the directives are applied to the scan, and each granted plan opens its
//!    lot (`manage.open_entry`) in the same tick (`WAVE2_CONTRACT` §6: the lot
//!    exists from the entry commit, quantity 0). Before it, a starter lot's
//!    scenario that closed takes its plan with it (`manage.on_candidate_closed`)
//!    and a trigger of a candidate with an open starter lot is that lot's main
//!    entry (`manage.on_main_trigger`), not a draft; after the triggers, each
//!    account's waiting candidates of a starter package are offered their
//!    starter (`plan::plan_starters`, `STRATEGY.md` §5-2), on the account's
//!    cash less every buy the tick already planned.
//! 8. One [`TickCommit`]: candidate rows compared-and-swapped on the row
//!    version last read or committed, Families, the allocations, the position
//!    rows, the plans — exits first, protective first among them — the
//!    cancels, and the execution cursor when it moved. No decision tape, run,
//!    trial or no-trade row is kept (generation 29); the tick reports its
//!    no-trade count.
//!
//! A tick that changed nothing commits nothing and takes no tick number; a
//! commit's receipt numbers it (the `TICK_MARK` receipt), so a restarted runner
//! numbers its next tick after the last committed one.
//!
//! # Scenario follow-up
//!
//! The discovery planner builds an `OBSERVING` candidate's scenario on a view
//! of its instrument (`discovery.rs`, "Scenarios"), and a candidate turns
//! `OBSERVING` in the scan step of the very tick that discovered it — after
//! the planner read that tick's views. Without a later view it waits: on
//! 2026-10-12 the boot after the KR close discovered 1,691 candidates at
//! 16:39:08 and one got its scenario (lead 46, decision a). So the instruments
//! whose candidates turned `OBSERVING` at a tick that decided are owed a
//! follow-up: the next tick that decides hands the decision inputs — and only
//! them, never the scan's entry step or management — common truth's view of
//! each such instrument its own views do not carry, at the tick's instant
//! ([`TickReport::followup_views`]). The planner builds the scenario if its
//! inputs are there (the latest completed `entry.trigger_tf` close, the ATR)
//! and waits otherwise, exactly as on a delivered view; the entry is decided
//! on the next delivered view. The first tick that decides after a boot owes
//! it to every instrument with an `OBSERVING` candidate (the boot's views skip
//! instruments with open candidates of a member's version), so a restarted runner owes what an
//! uninterrupted one owed. A refused commit owes it again.
//!
//! # No journal
//!
//! FIX-1025 B2/B3: nothing journals a tick's inputs (runtime generation 29
//! dropped `runner_journal`). What a restart continues from is the stored
//! rows — candidates, positions, Families, holds, the engine sequence, the
//! tick number and the execution cursor — the lake (today's tape, the daily
//! feeds, the minute history) and the broker. A source's place, the backlog,
//! deferred decision inputs and the last session close live in the process
//! only: a restart takes today's tape from the lake again, every daily feed
//! from its first fact, and the decision inputs anew.
//!
//! Common truth runs on the **wall instant on both clock axes**: a fact's
//! receipt instant is exactly what a seed in another process applies it at,
//! which the OS monotonic clock of a new process cannot reproduce. The OS
//! clock's own health is the host's (`OPS-17`, `HostService::clock`), which is
//! what refuses new risk on a wall step.
//!
//! # Refusals
//!
//! A `HostService::commit_tick` refusal (`HostError::Contract`) wrote nothing
//! (`WAVE2_CONTRACT` §3). The scan and management are restored from
//! `runner_state`, the sequence cursor with them; common truth already applied
//! the tick's inputs; the decision inputs the tick applied are deferred. The next tick runs
//! **exits first**: inputs flow, execution events and management run, and no
//! decision input, scan step or planner batch is taken, so its commit holds
//! exits, cancels and position state only.
//!
//! Any other commit error — the writer fenced, a failure inside the
//! transaction — is returned to the caller after the same restore: a call's
//! changes (a cancel marked sent, a hold recorded, the sequence it issued) are
//! in the in-memory scan and management already and may not outlive the
//! commit that did not take them. A restore that cannot read the file is
//! retried before anything else at the next tick. A fenced writer takes no
//! further commit; the process is for its supervisor to restart.
//!
//! A pure producer's refusal of one call (scan, planner, management) changes
//! nothing of that producer and is reported in [`TickReport::refusals`]; the
//! rest of the tick proceeds.
//!
//! # Paper accounts
//!
//! `plan/LIVE.md` LIVE-13 U4: a KIS 모의투자 account ([`RunnerPaperAccount`],
//! [`Runner::boot_with_paper`]) is planned beside its market's Shadow account.
//! The scan, the scenario and the trigger are decided once per candidate; the
//! planner runs once per account — the Shadow account first, so a paper batch
//! never takes outbox room a Shadow decision needed — each on its own ledger,
//! and each grant is one `OrderIntent` and one lot of that account. Every gate
//! an entry has applies per account (kill, pause, drain, the clock, A11, VI,
//! stale data and quote, broker truth `MATCHED` for that account, cash with
//! the tick's earlier buys of that account, exposure caps, duplicates,
//! registered intents).
//!
//! * **Ids.** A Shadow account's intents, lots and exits keep exactly their
//!   ids — a restart finds a trigger's intent where it always did. A paper
//!   account's carry `#<account_id>` (`plan::account_suffix`):
//!   `buy:<candidate>@<ts>#KR-PAPER-1`, `lot:<candidate>@<ts>#KR-PAPER-1`,
//!   and every exit, leg and main entry derived from such a lot carries it
//!   through the lot id (`pm:lot:<candidate>@<ts>#KR-PAPER-1:<cause>:<ts>`).
//! * **The candidate follows the Shadow account.** Its `ORDER_PENDING`,
//!   `ACTIVE` and `WATCH` moves come from the Shadow account's order only; a
//!   paper account's grant, refusal, rejection, fill or unfilled end moves
//!   nothing (`manage.rs` `moves_candidate`). A paper account plans against
//!   the candidates as the scan left them, before the Shadow account's answer
//!   moved one, and its refusals commit no no-trade row — the ledger is the
//!   candidate's — but are reported ([`TickReport::account_notes`]).
//! * **Cash.** The sizing denominator is the lesser of the ledger's free cash
//!   and the broker's orderable cash (`HostService::broker_cash`, execd's
//!   `Wire::BrokerCash`). No observation, one `STALE` or `MISSING` or past its
//!   validity, one of another market or money scale, or no tradable list
//!   holds the account's new risk `NOT_READY` ([`TickReport::account_not_ready`])
//!   — never cash 0, never the ledger alone. New risk only: the account's
//!   exits, and the Shadow account, never read it.
//! * **Tradable list.** A paper account opens new risk only in the
//!   instruments of its contest's list ([`RunnerPaperAccount::tradable`]); an
//!   exit is always allowed.
//! * **Hand-off.** Each plan goes out in its account's mode — a paper
//!   account's `PAPER` (`HostService::commit_tick_with_modes`) — in the
//!   tick's one commit.
//! * **Admission.** A paper account whose ledger opens after the boot
//!   (U5c: on the broker's first usable deposit, `shadow_config::RunnerPaper`)
//!   joins with [`Runner::admit_paper`], refused as the boot refuses it, and
//!   is planned from the next tick on.
//!
//! # SLA samples
//!
//! On the engine clock ([`Clock`], its monotonic axis): REACTION = the tick's
//! instant (inputs about to be admitted) → the scan done, one sample per tick
//! whose views reached the scan; POSITION = the execution page about to be
//! read → the commit of a plan a lot of that page decided after a fill, one
//! sample per such lot. `local.rs` hands them to `Sampler::note_reaction` /
//! `note_position`.
//!
//! # Not decided here
//!
//! The discovery predicate, the scenario coordinates and the Family classifier
//! ([`DecisionInputs`]: `discovery.rs` `DiscoveryPlanner`, or injected lines),
//! the provider's daily history ([`DailyBackfill`]: `lake_daily.rs`), the
//! book ([`QuoteSource`]: `quotes.rs` `LakeQuotes`, the collector's `quotes`
//! dataset), execd's driver and the process loop (`local.rs`).

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use chrono::{Datelike, Days, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use stock_data::calendar::{MarketCalendar, SessionState, local_datetime, market_tz};
use stock_data::macro_window::MacroWindow;
use stock_data::resample::{SessionPolicy, session_interval};
use stock_data::structure::build_structures_below;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::family::Family;
use stock_domain::instrument::InstrumentId;
use stock_domain::lake::{LAKE_CANONICAL, bars_partition};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_domain::scenario::{Horizon, ScenarioEnvelope};
use stock_domain::time::Pit4;
use stock_execution::{AccountKey, FeeSchedule, OrderEvent, PreflightQuote, PriceBand};
use stock_position::{
    AccountId, AccountSnapshot, PositionExposure, PositionPhase, Purpose, SectorId,
};
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::config::digest;
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::{ConditionStatement, ServiceKind};
use stock_runtime::no_trade::NoTradeRecord;
use stock_runtime::tape::StepKind;
use stock_strategy::candidate_grade::{CandidateGradeReport, S04_STRATEGY_ID, grade_candidate};
use stock_strategy::lifecycle::{
    CandidateRecordWire, CandidateRegistry, DiscoverySignal, ScenarioFacts,
};
use stock_strategy::registry::capability::{self, CapabilityId, CapabilityRegistry};
use stock_strategy::registry::store::ActiveSet;
use stock_strategy::swing_ladder::{ApproachSide, decide_starter_band};
use stock_strategy::x1_floor::X1Floor;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::BARS_DATASET;

use super::daily_values::DailyValueBook;
use super::derive::{Derivation, SessionInputs};
use super::derive_basis::PriceBasisBook;
use super::derive_grade::GradeBook;
use super::derive_reference::ReferenceBook;
use super::disclosure::{self, DisclosureGate};
use super::forecast_inputs::{
    ForecastContext, RegimeReading, WindowRefusal, benchmark_basis, benchmark_regime,
    benchmark_regime_on, indicator_adv, indicator_rsi, sector_strength,
};
use super::gate_preview::{
    GatePreview, PREVIEW_BUDGET, PREVIEW_MAX_PER_RUN, PREVIEW_MIN_PER_RUN, PreviewOutcome,
};
use super::hot_set::CandidateHints;
use super::junk_filter;
use super::lake_daily::{LakeDailySource, RefusedRow};
use super::lake_intraday::{self, IntradayHistory};
use super::lake_tail::{LakeTailSource, TailTape};
use super::liquidity_floor::{self, KrFloorReading};
use super::manage::{
    AccountGates, BrokerPosition, CandidateMove, Cause, EntryOpening, ExecutionFact, ExtendedMark,
    FocusNote, HoldEvidence, HoldReason, InstrumentGates, LiveFrameRoom, LotFreeze, LotOrigin,
    LotSnapshot, ManageBatch, ManageError, ManageGates, ManageOutput, ManageRuntime,
    ManageSnapshot, Mark, PlanFunding, ProtectRequest, QuoteState, ViState, ViUnknown, entry_atr,
    in_close_confirm_span, last_readable_end, readable_bars,
};
use super::plan::{
    BasisEvidence, BasisNotReady, BasisSector, CandidateDirective, DesignationGate, GateInput,
    HeldTrigger, InstrumentFacts, LiveCaps, MacroDial, MarkedHolding, PlanAccount, PlanBatch,
    PlanInput, PlanMarket, PlanPolicy, SUPPORTS_NO_KEY_LEVELS, SUPPORTS_NONE_BELOW,
    SUPPORTS_UNREADABLE, SetupCapital, SizingContext, SkippedDraft, StarterBatch, StarterDraft,
    StarterInput, Statistic, UNCLASSIFIED_SECTOR, account_suffix, draft_decided_at,
    entry_intent_id, judge_one, plan_together, plans_starter, starter_draft, takes_starter,
};
use super::regime_basis::{BasisRead, RegimeBasisBook, RegimeBasisTable};
use super::regular_sessions::{KrX1Reading, RegularReadReport, RegularSessionBook, RvolBaseline};
use super::runner_facts::{HeldFloor, hold_floor};
use super::runner_inputs::{DesignationReading, LakeInputs};
use super::scan::{
    DraftSource, EntryIntentDraft, FamilyFact, PackageReadiness, PlanFailure, PreviewSource,
    ScanOutput, ScanRuntime, ScanSnapshot, draft_for, fact_event_id, waits_for_entry,
};
use super::setup_priority::SetupPriorityTable;
use super::universe_gate::{GateInputs, UniverseExclusion, UniverseGate, completed_session};
use super::us_universe_gate;
use super::valuation::{
    MarkBook, Observation, ValuationSnapshot, account_row, choose_mark, instrument_row, lot_row,
    scenario_row,
};
use super::{
    BarRejected, BarStore, BootInputs, IngestClock, LakeReplaySource, MarketSource,
    RuntimeComposition, RuntimeInput, SourceError, SourceProvenance, TruthView, bar_timeframe,
};
use crate::execution::{
    AllocationCommit, CancelRequest, CandidateCommit, CapitalView, CrashPoint,
    ExecutionEventRecord, ExecutionPlan, HoldRecord, HumanResolution, HumanResolutionKind,
    HumanWait, JudgeEntityKind, JudgeViewRow, JudgeViewSubject, OpenLot, PositionCommit,
    RunnerState, TickCommit, TickReceipt,
};
use crate::service::{Clock, HostError, HostService, ReadinessSource, Result, Time};
use stock_data::screen::setups::Timing;
use stock_features::{QuoteObservation, Sources, TruthStamp, ViSource};
use stock_judge::machines::GateState;
use stock_strategy::disclosure::PolledFiling;
use stock_strategy::lifecycle::CandidateRecord;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};

/// Execution events one tick reads (`HostService::execution_events_after`).
pub const EXECUTION_PAGE: usize = 256;

/// The source names of the backlog and of the calendar's session closes; a
/// named source may not take either, nor start with [`LAKE_PREFIX`],
/// [`DAILY_PREFIX`] or [`TAIL_PREFIX`].
const BACKLOG_SOURCE: &str = "backlog";
const CALENDAR_SOURCE: &str = "calendar";
const LAKE_PREFIX: &str = "lake:";

/// The prefix of a tail's source name, `tail:<market>`.
const TAIL_PREFIX: &str = "tail:";

/// The capability every print of an instrument arrives on: the mark source,
/// and the execution-critical market event where a market binds it.
const PRINTS: &str = "OHLCV.S1";

/// The capability a minute tape's completed bars arrive on (`TailFeed` of
/// `timeframe` `M1`): where a market binds it, a market event of an
/// instrument the socket does not carry.
const MINUTES: &str = "OHLCV.M1";

/// How far ahead a session is looked for, in calendar days: a runner whose
/// calendar names no trading day within two weeks has no session to run.
pub(super) const SESSION_SEARCH_DAYS: u64 = 14;

/// The prefix of the active `daily:<market>` and pinned preceding-month
/// `daily:HISTORY:<market>:<partition>` sources.
const DAILY_PREFIX: &str = "daily:";

/// How often a daily feed's partition is probed for a newer generation, on
/// the engine clock. `[U]` prior: a provider's daily bar is committed once
/// after the close; a minute's delay costs nothing and keeps the lake reads
/// off every tick.
pub const DAILY_PROBE_NS: i64 = 60_000_000_000;

/// Drains of one tick's derivation loop: facts derived from a view are
/// drained in turn. A view of a derived fact can derive again (a daily fact feeds the market's
/// regime and breadth, which the grade reads), so a boot over the whole board runs a few rounds;
/// past this many the loop stops for the tick and names what kept deriving
/// (`DERIVATION_UNSETTLED`, [`Runner::drain_truth`]) — 8 stopped the 10-20 boot before it served.
const DERIVE_ROUNDS: usize = 32;

const MINUTE_NS: i64 = 60_000_000_000;
/// How long before a market's regular open its intraday lanes are seeded
/// ([`Runner::seed_intraday_due`]).
const INTRADAY_SEED_LEAD_NS: i64 = 30 * MINUTE_NS;

/// Whether a market's intraday lanes are seeded now
/// ([`Runner::seed_intraday_due`]): once per market-local date — at the boot
/// whatever the hour, else from [`INTRADAY_SEED_LEAD_NS`] before the regular
/// open of `today`'s session (`open_ns`; `None` = the calendar closes the day).
fn intraday_seed_due(
    last: Option<NaiveDate>,
    today: NaiveDate,
    boot: bool,
    open_ns: Option<i64>,
    now_ns: i64,
) -> bool {
    if last.is_some_and(|last| last >= today) {
        return false;
    }
    boot || open_ns.is_some_and(|open| now_ns >= open.saturating_sub(INTRADAY_SEED_LEAD_NS))
}

// ── configuration ────────────────────────────────────────────────────────────

/// The boot document, byte for byte, and the digest it is pinned to
/// (`BootInputs::load`). Loaded once for common truth and once more for the
/// history warmup's scratch composition, so the two read one pinned table.
pub struct PinnedBoot {
    /// The document.
    pub bytes: Vec<u8>,
    /// Its sha256, as the launcher pinned it.
    pub sha256: String,
}

/// One account and its venue's fee schedule. One per market: KR and US
/// capital never mix.
pub struct RunnerAccount {
    /// The account.
    pub key: AccountKey,
    /// The fee schedule of the account's market, as the venue charges it: the
    /// planner reserves an entry's fee budget from it ([`PlanPolicy::v1`]).
    pub fees: FeeSchedule,
}

/// A KIS 모의투자 account the runner plans beside its market's Shadow
/// account (`plan/LIVE.md` LIVE-13 U4, module doc "Paper accounts"): every
/// decision the Shadow account takes is planned for it too, on its own
/// ledger, and handed off `PAPER`.
#[derive(Clone, Debug)]
pub struct RunnerPaperAccount {
    /// The account: its own label (never a Shadow account's), in a market a
    /// Shadow account of this runner trades.
    pub key: AccountKey,
    /// The fee schedule the paper venue charges (`PaperCostSchedule`):
    /// what an entry's fee budget is reserved from.
    pub fees: FeeSchedule,
    /// The instruments the account may open new risk in — the contest's
    /// tradable list (`execution::kis_venue::load_contest_universe`) as the
    /// deployment's instrument ids — or why the list is not known: then the
    /// account's new risk is `NOT_READY` (its exits never are).
    pub tradable: std::result::Result<BTreeSet<String>, String>,
}

/// A live account the runner plans beside its market's Shadow account
/// ([`Runner::admit_live`], `plan/impl/STAGE-BOUNDARIES.md` §9-1): the
/// operator file's `[[live]]` entry, its plans handed off `LIMITED_LIVE` to
/// the live execd (§9-5). It plans as a paper account does — its own ledger,
/// against the candidates as the scan left them, its new risk ready while its
/// broker's cash is usable (`paper_cash`) — in its market's every instrument.
/// Whether an order is sent stays execd's: the account's ON (check 5) and its
/// venue's caps.
#[derive(Clone, Debug)]
pub struct RunnerLiveAccount {
    /// The account: its own label, in a market a Shadow account of this
    /// runner trades.
    pub key: AccountKey,
    /// The fee schedule its venue books fills with (`ShadowConfig::order_fees`).
    pub fees: FeeSchedule,
    /// Its declared largest new-risk order: an amount at its money scale, or a share of its
    /// broker evaluation (`execution::live_caps::CapRule`).
    pub order_notional_cap: crate::execution::live_caps::CapRule,
    /// Its declared most new risk per KST trade date, in the same form.
    pub daily_new_risk_cap: crate::execution::live_caps::CapRule,
    /// Its venue (the `[[live]]` entry's `venue`): what the venue refuses is the account's
    /// capability (`AccountGates::opposite_buy_refused`, FLOW-1018 §1-9).
    pub venue: stock_execution::BrokerVenue,
}

/// [`RunnerPaperAccount::tradable`] from a contest's list as read
/// (`load_contest_universe`) and the deployment's instrument → KRX code
/// table: every instrument whose code the list holds. A list that did not
/// read stays the error it was — never an empty list, which would read as
/// "nothing tradable" rather than "not known".
pub fn contest_tradable<'a>(
    universe: &std::result::Result<crate::execution::kis_venue::ContestUniverse, String>,
    codes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> std::result::Result<BTreeSet<String>, String> {
    let universe = universe.as_ref().map_err(Clone::clone)?;
    Ok(codes
        .into_iter()
        .filter(|(_, code)| universe.contains(code))
        .map(|(instrument, _)| instrument.to_owned())
        .collect())
}

/// One committed lake partition replayed as a market source
/// ([`LakeReplaySource`]).
#[derive(Clone, Debug)]
pub struct LakeFeed {
    /// Partition below the lake's `bars` dataset (`market=KR/tf=S1/date=…/…`).
    pub partition: String,
    /// The provider registry route its facts enter common truth under.
    pub route: String,
    /// The provider they are attributed to.
    pub provider: ProviderId,
    /// Which recorded clock is their ingest instant.
    pub ingest: IngestClock,
}

/// One market's `S1` prints as the collector commits them
/// ([`LakeTailSource`], `lake_tail.rs`): every bucket partition of the
/// session's date, read again as its generation moves — a source named
/// `tail:<market>`, read up to the boot before the first tick ("Boot" step 3).
#[derive(Clone, Debug)]
pub struct TailFeed {
    /// The market whose day is followed.
    pub market: MarketId,
    /// The route its facts enter common truth under: the `OHLCV.S1` route,
    /// or the `OHLCV.M1` route of a minute tape.
    pub route: String,
    /// The provider they are attributed to.
    pub provider: ProviderId,
    /// The tape followed: `S1` (the socket's prints, `tail:<market>`) or `M1`
    /// (the collector's REST minute tape, `tail:<market>:M1`,
    /// `lake_tail.rs` "The minute tape"). At most one of each per market.
    pub timeframe: Timeframe,
}

/// A market source the caller built (the live pipeline, a test tape), named
/// for its cursor.
pub struct NamedSource {
    /// The cursor's name: unique, neither `backlog` nor `calendar`, never
    /// `lake:…`, `daily:…` or `tail:…`.
    pub name: String,
    /// The source.
    pub source: Box<dyn MarketSource>,
}

/// The derived bar lanes common truth runs (`RuntimeComposition::with_bar_lanes`).
#[derive(Clone, Debug)]
pub struct LaneDeclaration {
    /// The timeframes derived from the tape.
    pub timeframes: Vec<Timeframe>,
    /// The session policy the tape's bars were aggregated under.
    pub policy: SessionPolicy,
    /// The tape each market's lanes take
    /// (`RuntimeComposition::with_bar_lanes_by_market`; a market absent takes
    /// `S1`): `M1` = every instrument's lanes from the minute tape, so a
    /// socket slot that moves never moves a bar's source.
    pub sources: Vec<(MarketId, Timeframe)>,
}

/// The provider's daily bars as a market source ([`LakeDailySource`]): the
/// committed generation of the current month's `market=<M>/tf=D1/period=…`
/// partition of the lake, a source named `daily:<market>`.
///
/// The runner opens the month of the boot instant — the month before while
/// the month holds no committed generation yet — and at most once per
/// [`DAILY_PROBE_NS`] of the engine clock it reads the partition's `CURRENT`
/// and the `CURRENT` of the tick's month: a newer generation, or a new month
/// that holds one, is opened in place of the old one and spliced at the
/// source's availability watermark — every fact the new generation holds
/// below the latest availability already applied is skipped, and the facts at
/// that availability are offered again, which common truth deduplicates. The probe reads the lake on the tick's thread: one small file,
/// and one month's partition when it changed.
///
/// At boot the preceding month, if committed and distinct from the active
/// partition, is also pinned under its own source name and cursor. This
/// supplies the genuine preceding-session observations across a month
/// boundary through normal truth admission; it does not reset provider
/// health or alter freshness. Only the active source is periodically probed.
/// Both sources drain under the tick budget before new decisions are made.
///
/// Every generation is read for [`DailyFeed::instruments`] only
/// (`lake_daily.rs`, "The universe"): the month's partition also holds what
/// other jobs backfilled for the market, which is neither common truth nor
/// coverage here. What each generation opened left out is in its provenance
/// ([`Runner::daily_feeds`], [`TickReport::daily_opened`]).
#[derive(Clone, Debug)]
pub struct DailyFeed {
    /// The market whose daily partitions are read.
    pub market: MarketId,
    /// The `OHLCV.D1` route the facts enter common truth under.
    pub route: String,
    /// The provider they are attributed to.
    pub provider: ProviderId,
    /// Which recorded clock is their ingest instant.
    pub ingest: IngestClock,
    /// The instruments read: the deployment's universe of the market and the
    /// benchmark its derivations read — the daily backfill's instruments.
    /// At least one, none blank.
    pub instruments: BTreeSet<String>,
}

/// Common truth's own derivations, declared before its first input.
#[derive(Clone, Debug, Default)]
pub struct Derivations {
    /// Roll the provider's `D1` bars up into `W1`
    /// (`RuntimeComposition::with_weekly_from_daily`): one `OHLCV.D1` and one
    /// `OHLCV.W1` binding per market, the `W1` route admitting the `D1`
    /// provider.
    pub weekly_from_daily: bool,
    /// The capabilities the host derives
    /// ([`crate::composition::derive::DERIVED_CAPABILITIES`] or a subset of
    /// it), each onto every route the boot binds it to
    /// (`RuntimeComposition::with_derived_facts`); empty derives none. The
    /// deployment registers `SESSION.ACTIVITY`'s route under the `S1`
    /// provider and the daily-derived ones under the `D1` provider.
    pub facts: Vec<&'static str>,
    /// From this instant on, every `S1` bar this process's feeds print
    /// reaches common truth — [`Derivation::new`]'s `tape_from_ns`: a
    /// session that opened before it has session totals `DEGRADED`.
    pub tape_from_ns: i64,
    /// The benchmark instrument each market's `BENCHMARK.MA50_MA200` is read
    /// from (`derive_acc.rs`) — one per market that derives it, none
    /// otherwise ([`Derivation::with_benchmarks`]).
    pub benchmarks: Vec<(MarketId, String)>,
    /// Each board's benchmark, `(market, board, instrument)` (SB-56: a KR name's
    /// relative strength is read against its own board's index); context, never
    /// universe, its daily lane read like the market benchmark's.
    pub board_benchmarks: Vec<(MarketId, String, String)>,
    /// The directory the `acc_inputs.v1` snapshots are read below
    /// (`acc_inputs.rs`): `HIDDEN_GEM.GRADE`'s inputs, and the DART
    /// disclosure list of the A11 entry gate and the §7-1 ⑤ exit
    /// (`disclosure.rs`) — required when the grade is derived, and without it
    /// KR new risk is refused `DISCLOSURE_UNKNOWN`
    /// ([`Derivation::with_acc_inputs`]). Read at boot and again at every
    /// daily probe ([`DAILY_PROBE_NS`]); read only when a fact is derived.
    pub acc_inputs: Option<PathBuf>,
    /// The analysis lake root (`data/lake/analysis`) whose
    /// `instrument_reference` rows give the S04 grade its sector membership
    /// and market caps (`derive_reference.rs`): the KR pool's 1,000억 floor,
    /// the `MCAP_CAP` gate and the sector RS axis. Read at boot and again at
    /// every daily probe; `None` reads nothing — those axes stay undecided and
    /// the KR RS / factor maps unbuilt (`derive_grade.rs`).
    pub analysis_lake: Option<PathBuf>,
    /// The features lake root (`data/lake/features`) whose instrument-scope
    /// sets the runner reads (`runner_inputs.rs`, `plan/DAT.md` DAT-24):
    /// `kr_status` — the KR designation the §5-1 A16 gate and the §2 universe
    /// gate read — and the §3-3 screeners' input tags. Read at boot and again
    /// at every daily probe; `None` reads nothing — every KR designation is
    /// unknown (KR new risk refused `DESIGNATION_UNKNOWN`, KR discoveries
    /// left out `NOT_READY`) and the input tags stay undecided.
    pub features_lake: Option<PathBuf>,
    /// The regime basis table (`regime_basis.rs`, 대표님 2026-10-06): the KR
    /// basis (the KR benchmark), the US sector → `SPY`/`QQQ` table and each
    /// basis's vol target the §5-3 `regime_mult` and `vol_mult` read, the US
    /// bases' daily bars read from the lake root at boot and at every daily
    /// probe. `None` reads none — every `vol_mult` and every US `regime_mult`
    /// stays 1.0 `NOT_READY` (the KR `regime_mult` reads the benchmark).
    pub regime_basis: Option<RegimeBasisTable>,
    /// The setup packages' capital priority table (`setup_priority.rs`,
    /// `plan/impl/STR-31-setups.md` §5, 정민님 2026-10-11): each pair's rank,
    /// ranking value and concurrency cap in its package, which the planner
    /// orders one tick's requests by. `None` gives no pair a row: the setup
    /// pairs rank in catalog order, each `priority_row_missing`.
    pub setup_priority: Option<SetupPriorityTable>,
    /// The directory the past sessions' regular totals are cached in
    /// (`regular_sessions.rs`, "The cache" — the runtime's state directory);
    /// `None` = no cache: every boot reads its window from the lake.
    pub regular_cache: Option<PathBuf>,
}

/// What a Shadow trial states that the runtime cannot prove: the deployment's
/// own facts, recorded as supplied. Every field is non-blank.
///
/// A trial's cost model is not among them: it is the version of its
/// account's fee schedule ([`RunnerAccount::fees`]) — the schedule execd's
/// venue of that market prices with — so a deployment of several markets
/// states each market's own, never one for all.
#[derive(Clone, Debug)]
pub struct TrialProvenance {
    /// Universe snapshot the run traded from.
    pub universe_snapshot: String,
    /// Corporate-action revision in force.
    pub corporate_action_revision: String,
    /// execd's fill model (`REALISTIC_FILL_RULE_ID` in a Shadow deployment):
    /// another process's configuration.
    pub execution_model_version: String,
    /// The single axis the deployment registered as changed.
    pub preregistered_change_axis: String,
}

/// Everything [`Runner::boot`] needs.
pub struct RunnerConfig {
    /// The pinned boot document.
    pub boot: PinnedBoot,
    /// One account per market.
    pub accounts: Vec<RunnerAccount>,
    /// The quote tolerance, in ns: the `StaleThresholds::quote_ns` execd's
    /// venue preflight holds a non-protective order's quote to (check 13).
    /// One value for the deployment — the caller builds the venue's
    /// thresholds and this field from the same number — because the planner
    /// sizes an entry only on a quote preflight accepts ([`PlanPolicy::v1`])
    /// and management calls a lot's quote usable by the same age. Positive.
    pub quote_max_age_ns: i64,
    /// The lake root the feeds, the tails, the daily feeds and the history
    /// are read from.
    pub lake_root: Option<PathBuf>,
    /// The partitions replayed as today's market, each a source `lake:<partition>`.
    pub feeds: Vec<LakeFeed>,
    /// The day's partitions followed as they are committed, at most one tail
    /// per market and none on the route of a lake feed.
    pub tails: Vec<TailFeed>,
    /// The provider's daily bars, at most one feed per market.
    pub daily_feeds: Vec<DailyFeed>,
    /// Past sessions' partitions: the bar store's warmup, never common truth.
    pub history: Vec<LakeFeed>,
    /// Other market sources.
    pub sources: Vec<NamedSource>,
    /// Derived bar lanes; `None` derives nothing.
    pub bar_lanes: Option<LaneDeclaration>,
    /// The weekly roll-up and the derived facts.
    pub derivations: Derivations,
    /// The ReleaseBundle identity every run executes.
    pub release_identity: String,
    /// The execution mode: [`ExecutionMode::Shadow`], and nothing else.
    pub mode: ExecutionMode,
    /// What trials state that the runtime cannot prove.
    pub trial: TrialProvenance,
    /// The discovery, scenario, Family and close producers.
    pub inputs: Box<dyn DecisionInputs>,
    /// The book.
    pub quotes: Box<dyn QuoteSource>,
    /// Provider daily history (`lake_daily.rs` `LakeDailyBackfill`), admitted
    /// as knowable at the boot; `None` warms nothing daily.
    pub daily: Option<Box<dyn DailyBackfill>>,
}

/// How much one tick may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickBudget {
    /// Market inputs one tick applies, `1..=` the boot's `queue_capacity`: a
    /// drained queue never holds more of one route than one tick applies, so
    /// a source's fact is never handed back.
    pub inputs: usize,
}

// ── injected producers ───────────────────────────────────────────────────────

/// Decision inputs whose producers live outside the scan: discovery signals,
/// scenario coordinates, Families and closes (`discovery.rs`
/// `DiscoveryPlanner` is the production one).
#[derive(Clone, Debug, Default)]
pub struct Injected {
    /// What the producer could not use this tick (`discovery.rs` `PlanFault`):
    /// reported once per scope, code and session (`TickReport::discovery_faults`),
    /// never applied.
    pub discovery_faults: Vec<super::discovery::PlanFault>,
    /// Discovery hits, each with the strategy id it is for.
    pub signals: Vec<(DiscoverySignal, String)>,
    /// Scenario coordinates for a candidate, with the instant they attach at.
    pub scenario_facts: Vec<(CandidateId, ScenarioFacts, Pit4)>,
    /// What the V2 factory decided for a scenario of `scenario_facts`
    /// (`discovery.rs` `ScenarioNote`): reported when its scenario attaches.
    pub scenario_notes: Vec<super::discovery::ScenarioNote>,
    /// Coordinates of the next revision of a `SCENARIO_READY` candidate's scenario
    /// (TRADING-PIPELINE §7-3, `ScanRuntime::on_scenario_revision`), applied after the
    /// tick's attaches, with the instant they apply at; their notes are in
    /// `scenario_notes`.
    pub scenario_revisions: Vec<(CandidateId, ScenarioFacts, Pit4)>,
    /// The restated D1 bars (end, revision) the discovery planner rebuilt a ready candidate's
    /// first scenario on (`discovery.rs` `DiscoveryPlan::basis_composed`): kept by the scan
    /// (`ScanRuntime::note_basis_composed`), so each is composed once a boot. Not journaled.
    pub basis_composed: Vec<(CandidateId, (i64, u32))>,
    /// The latest Family of an instrument.
    pub families: Vec<FamilyFact>,
    /// Candidates to close at the tick's instant, for a reason their producer
    /// owns, with the producer's code saying why (`STALE_BREAKOUT`,
    /// `DETECTION_ENDED`, `DETECTION_SUPERSEDED`, a factory refusal's code):
    /// the scan records no evidence of its own for such a close, so the code
    /// is the close's provenance — reported as the close's evidence ([`TickReport::candidates_closed`]).
    pub closes: Vec<(CandidateId, CandidateTerminalReason, String)>,
}

impl Injected {
    fn extend(&mut self, other: Injected) {
        self.signals.extend(other.signals);
        self.scenario_facts.extend(other.scenario_facts);
        self.scenario_notes.extend(other.scenario_notes);
        self.scenario_revisions.extend(other.scenario_revisions);
        self.basis_composed.extend(other.basis_composed);
        self.discovery_faults.extend(other.discovery_faults);
        self.families.extend(other.families);
        self.closes.extend(other.closes);
    }
}

/// The producers of [`Injected`].
///
/// Called once per tick that is not exits first, after the tick's views were
/// drained and observed and its lots managed, before the scan steps on the
/// views, with the scan as it stands. A producer with a position of its own states it through
/// [`DecisionInputs::checkpoint`]; [`DecisionInputs::resume`] continues from one (the runner
/// keeps none across a restart since generation 29: a boot starts the producer anew).
pub trait DecisionInputs {
    /// The decision inputs due at `at`.
    fn on_views(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
    ) -> Result<Injected>;

    /// [`DecisionInputs::on_views`] with the price basis the runner's daily
    /// facts read (`derive.rs`, "The price basis") — the one a producer that
    /// reads the daily lanes must read them on; one that reads none ignores it.
    fn on_views_on(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
    ) -> Result<Injected> {
        let _ = basis;
        self.on_views(views, bars, scan, at)
    }

    /// [`DecisionInputs::on_views_on`] with the KRX ranking lists of the
    /// tick, restricted to the runner's KR universe (`ranks.rs`): the intraday
    /// momentum rule's source (`discovery.rs`). A producer that reads none
    /// ignores it.
    #[allow(clippy::too_many_arguments)]
    fn on_views_ranked(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
        ranks: &[(MarketId, super::ranks::RankBook)],
    ) -> Result<Injected> {
        let _ = ranks;
        self.on_views_on(views, bars, scan, at, basis)
    }

    /// [`DecisionInputs::on_views_ranked`] with the REST minutes `rest` of the
    /// observing intraday momentum candidates (SB-65 (a), `discovery.rs`
    /// [`super::discovery::RestMinutes`]) and the disclosure seeds `seeds`
    /// ([`super::discovery::CatalystSeed`]). A producer that reads none ignores
    /// them.
    #[allow(clippy::too_many_arguments)]
    fn on_views_momentum(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
        ranks: &[(MarketId, super::ranks::RankBook)],
        rest: &super::discovery::RestMinutes,
        seeds: &[super::discovery::CatalystSeed],
    ) -> Result<Injected> {
        let _ = (rest, seeds);
        self.on_views_ranked(views, bars, scan, at, basis, ranks)
    }

    /// The producer's position; `None` = it keeps none.
    fn checkpoint(&self) -> Option<serde_json::Value> {
        None
    }

    /// Continues from a [`DecisionInputs::checkpoint`]. A producer
    /// that keeps no position has nothing to continue from.
    fn resume(&mut self, checkpoint: &serde_json::Value) -> Result<()> {
        let _ = checkpoint;
        Ok(())
    }
}

/// No decision inputs: nothing is discovered.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoDecisionInputs;

impl DecisionInputs for NoDecisionInputs {
    fn on_views(
        &mut self,
        _views: &[TruthView],
        _bars: &BarStore,
        _scan: &ScanRuntime,
        _at: Pit4,
    ) -> Result<Injected> {
        Ok(Injected::default())
    }
}

/// Decision inputs replayed from JSON lines, each due from its `due_ns` on —
/// the stand-in for the S-4b producers in tests and drills.
///
/// One object per non-blank line, `due_ns` non-decreasing, carrying exactly
/// one of:
///
/// | key | fields |
/// |---|---|
/// | `signal` | `strategy_id`, `instrument_id`, `structural_scope`, `horizon`, `at` (Pit4) |
/// | `scenario` | `candidate_id`, `scenario_id`, `entry_price`, `stop_price`, `target_price` (`{raw, scale}` or null), `expiry_at_ns`, optional `structure_floor` (`{raw, scale}`), `at` |
/// | `family` | `instrument`, `family`, `at` (the scan's `FamilyFact`) |
/// | `close` | `candidate_id`, `why`, `code` |
///
/// A tick at decision instant `t` takes every line with `due_ns <= t` not
/// taken yet; the checkpoint is how many were taken.
#[derive(Clone, Debug, Default)]
pub struct JsonlDecisionInputs {
    lines: Vec<(i64, Injection)>,
    consumed: usize,
}

/// One parsed line.
#[derive(Clone, Debug)]
enum Injection {
    Signal(DiscoverySignal, String),
    Scenario(CandidateId, Box<ScenarioFacts>, Pit4),
    Family(FamilyFact),
    Close(CandidateId, CandidateTerminalReason, String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InjectionLine {
    due_ns: i64,
    #[serde(default)]
    signal: Option<SignalWire>,
    #[serde(default)]
    scenario: Option<ScenarioWire>,
    #[serde(default)]
    family: Option<FamilyFact>,
    #[serde(default)]
    close: Option<CloseWire>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonlCheckpoint {
    consumed: u64,
}

impl JsonlDecisionInputs {
    /// Parses the lines; a malformed line, a line carrying no or two
    /// injections, or a `due_ns` below the line before refuses them all.
    pub fn parse(text: &str) -> Result<JsonlDecisionInputs> {
        let mut lines = Vec::new();
        let mut floor = i64::MIN;
        for (number, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let bad = |reason: String| {
                HostError::Composition(format!("decision input line {}: {reason}", number + 1))
            };
            let parsed: InjectionLine =
                serde_json::from_str(line).map_err(|error| bad(error.to_string()))?;
            if parsed.due_ns < floor {
                return Err(bad("due_ns goes back".to_owned()));
            }
            floor = parsed.due_ns;
            let mut items = Vec::new();
            if let Some(signal) = parsed.signal {
                let (signal, strategy) = signal.into_kernel().map_err(bad)?;
                items.push(Injection::Signal(signal, strategy));
            }
            if let Some(scenario) = parsed.scenario {
                let (candidate, facts, at) = scenario.into_kernel();
                items.push(Injection::Scenario(candidate, Box::new(facts), at));
            }
            if let Some(family) = parsed.family {
                items.push(Injection::Family(family));
            }
            if let Some(close) = parsed.close {
                items.push(Injection::Close(close.candidate_id, close.why, close.code));
            }
            let [item] = <[Injection; 1]>::try_from(items)
                .map_err(|items| bad(format!("carries {} injections, not one", items.len())))?;
            lines.push((parsed.due_ns, item));
        }
        Ok(JsonlDecisionInputs { lines, consumed: 0 })
    }

    /// Lines not taken yet.
    pub fn remaining(&self) -> usize {
        self.lines.len() - self.consumed
    }
}

impl DecisionInputs for JsonlDecisionInputs {
    fn on_views(
        &mut self,
        _views: &[TruthView],
        _bars: &BarStore,
        _scan: &ScanRuntime,
        at: Pit4,
    ) -> Result<Injected> {
        let mut due = Injected::default();
        while let Some((due_ns, item)) = self.lines.get(self.consumed)
            && *due_ns <= at.decision_at_ns()
        {
            match item.clone() {
                Injection::Signal(signal, strategy) => due.signals.push((signal, strategy)),
                Injection::Scenario(candidate, facts, attach_at) => {
                    due.scenario_facts.push((candidate, *facts, attach_at));
                }
                Injection::Family(fact) => due.families.push(fact),
                Injection::Close(candidate, why, code) => due.closes.push((candidate, why, code)),
            }
            self.consumed += 1;
        }
        Ok(due)
    }

    fn checkpoint(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({ "consumed": self.consumed }))
    }

    fn resume(&mut self, checkpoint: &serde_json::Value) -> Result<()> {
        let JsonlCheckpoint { consumed } = serde_json::from_value(checkpoint.clone())?;
        let consumed = usize::try_from(consumed)
            .ok()
            .filter(|consumed| *consumed <= self.lines.len())
            .ok_or(HostError::Contract(
                "the checkpoint took more decision input lines than there are",
            ))?;
        self.consumed = consumed;
        Ok(())
    }
}

/// The top of book of an instrument at a decision instant — the collector's
/// book as the lake holds it (`quotes.rs` `LakeQuotes` over the `quotes`
/// dataset `stock-stream --quotes` commits). Without one — [`NoQuotes`], or
/// no book knowable yet — the planner refuses the Shadow entry
/// `DATA_NOT_READY` ("quote absent", `plan.rs` gate 3) and management sees
/// the quote absent, so protective `MARKET` exits and resting `LIMIT`s still
/// pass.
///
/// The same source states the instrument's KRX VI state (`vi.rs`): `LakeQuotes`
/// reads the collector's polled `vi_state` below the same lake root. A source
/// that keeps none answers KR `Unknown { NoSource }` — every new-risk order on
/// a KR instrument then holds `VI_UNKNOWN` (`STRATEGY.md` §5-1 X-3), exits do
/// not read it — and the US `NotApplicable`.
pub trait QuoteSource {
    /// The book of `instrument` as of `at_ns`, when there is one.
    fn quote(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<PreflightQuote>>;

    /// The depth of `instrument`'s newest book as of `at_ns` (`quotes.rs`
    /// [`super::quotes::BookDepth`], SB-64): `None` when there is no book; a
    /// source that keeps no ladder answers `None`.
    fn book_depth(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<super::quotes::BookDepth>> {
        let _ = (market, instrument, at_ns);
        Ok(None)
    }

    /// `instrument`'s trade flow of the session as of `at_ns` (`quotes.rs`
    /// [`super::quotes::SessionFlow`], SB-64): `None` without a flow row; a
    /// source that keeps none answers `None`.
    fn session_flow(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<super::quotes::SessionFlow>> {
        let _ = (market, instrument, at_ns);
        Ok(None)
    }

    /// `instrument`'s trade flow of the day by minute as of `at_ns` (`quotes.rs`
    /// [`super::quotes::minute_flow`], FLOW-1018 §1-7 '프로필': a strong band's CVD confirmation):
    /// `None` without a flow row; a source that keeps none answers `None`.
    fn minute_flow(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<Option<stock_features::MinuteFlow>> {
        let _ = (market, instrument, at_ns);
        Ok(None)
    }

    /// The VI state of `instrument` as of `at_ns` (`vi.rs`, "The answer").
    /// Never an error: what cannot be read is unknown, and new risk holds.
    fn vi(&mut self, market: MarketId, instrument: &str, at_ns: i64) -> ViState {
        let _ = (instrument, at_ns);
        match market {
            MarketId::Kr => ViState::Unknown {
                why: ViUnknown::NoSource,
            },
            MarketId::Us => ViState::NotApplicable,
        }
    }

    /// The day's VI answers of a KR `instrument` as of `at_ns` for the feature layer (`vi.rs`
    /// [`super::vi::LakeVi::vi_source`]); a source that keeps none answers `NoSource`.
    fn vi_source(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> stock_features::ViSource {
        let _ = (market, instrument, at_ns);
        stock_features::ViSource::NoSource
    }

    /// The broker's own daily limits of `instrument` as of `at_ns`
    /// (`vi.rs` [`super::vi::LakeVi::broker_limits`], D-5-BAND-VI): evidence
    /// set beside the limits the runner computes, never a decision input. A
    /// source that keeps none answers `None`.
    fn broker_limits(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Option<PriceBand> {
        let _ = (market, instrument, at_ns);
        None
    }

    /// The KRX ranking lists of `market` as of `at_ns` (`ranks.rs`, "The
    /// answer"), the intraday momentum rule's source. Never an error: what
    /// cannot be read lists nobody, and says why. A source that keeps none
    /// answers KR `Unknown { NoSource }` and the US `NotApplicable`.
    fn ranks(&mut self, market: MarketId, at_ns: i64) -> super::ranks::RankBook {
        let _ = at_ns;
        super::ranks::RankBook::no_source(market)
    }

    /// The sector indexes of `market` as of `at_ns` (`sector_index.rs`, "The answer": KR the
    /// industry indexes, US the index ETFs), the intraday sector readings' source (SB-64). Never
    /// an error: what cannot be read says why. A source that keeps none answers `NoSource`.
    fn sector_indexes(
        &mut self,
        market: MarketId,
        at_ns: i64,
    ) -> super::sector_index::SectorIndexBook {
        let _ = (market, at_ns);
        super::sector_index::SectorIndexBook::no_source()
    }
}

/// No book: no Shadow entry is ever planned.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoQuotes;

impl QuoteSource for NoQuotes {
    fn quote(&mut self, _: MarketId, _: &str, _: i64) -> Result<Option<PreflightQuote>> {
        Ok(None)
    }
}

/// Provider daily bars (`D1`, and the `W1` rolled up from them) a boot warms
/// the bar store with — `lake_daily.rs` `LakeDailyBackfill`.
///
/// Called once per boot with `until_ns` = the boot's instant (every boot is a
/// first boot since generation 29): a generation committed after the earliest
/// market midnight — a history rewrite of a month no daily feed opens — reaches
/// the store.
pub trait DailyBackfill {
    /// Admits the daily history knowable at `until_ns` into `bars`; returns
    /// how many bars were admitted.
    fn backfill(&mut self, bars: &mut BarStore, until_ns: i64) -> Result<usize>;

    /// The readiness probe only (`readiness_probe.rs`): read a commit-clock
    /// history as of the backfill's instant, recording each month not read at
    /// `CURRENT` in `reads` (`lake_daily.rs`
    /// `LakeDailyBackfill::read_as_of_generations`). `false` = this backfill
    /// has no such mode (its rows keep their own clocks). A live boot never
    /// calls it.
    fn read_as_of_generations(&mut self, reads: super::lake_daily::AsOfReads) -> bool {
        let _ = reads;
        false
    }

    /// The boot's warmup: [`DailyBackfill::backfill`] at `until_ns`, but a
    /// market whose history the lake restated after `until_ns` (by `now_ns`,
    /// the boot's instant) under a clock that no longer tells which rows were
    /// knowable at `until_ns` is taken at `now_ns` and named in
    /// [`DailyWarmup::restated`] (`lake_daily.rs`
    /// `LakeDailyBackfill::backfill_as_of`, "A restated history"). The
    /// default restates nothing: a history whose rows keep their own clocks.
    fn warm(&mut self, bars: &mut BarStore, until_ns: i64, now_ns: i64) -> Result<DailyWarmup> {
        let _ = now_ns;
        Ok(DailyWarmup {
            admitted: self.backfill(bars, until_ns)?,
            restated: BTreeSet::new(),
        })
    }
}

/// What a boot's [`DailyBackfill::warm`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DailyWarmup {
    /// Bars admitted, daily and weekly.
    pub admitted: usize,
    /// The market codes whose history was restated and taken at the boot's
    /// instant ("Boot" step 2): their daily feeds are taken from the first
    /// fact.
    pub restated: BTreeSet<&'static str>,
}

// ── report ───────────────────────────────────────────────────────────────────

/// One management escalation: a `ManageOutput::Held` that carries its
/// evidence — `LEDGER_BEHIND` (the quantities), `REISSUE_BACKOFF` (the
/// refusal the wait answers), `RECONCILE_UNREPRESENTABLE` (the answer) and
/// `LOT_CONTRADICTION` (the fact or decision and its refusal). Management
/// records each once per episode; an ordinary gate's hold carries no evidence
/// and is only counted ([`TickReport::holds`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Escalation {
    /// The lot.
    pub position_id: String,
    /// What decided it.
    pub cause: Cause,
    /// Which escalation.
    pub reason: HoldReason,
    /// Its evidence, as management stated it.
    pub detail: String,
}

/// A candidate a tick closed, with what the close read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedCandidate {
    /// The candidate.
    pub candidate_id: CandidateId,
    /// Why it ended.
    pub why: CandidateTerminalReason,
    /// The scan's evidence for an expiry or an invalidation (`scan.rs`,
    /// "Rows and evidence"); `close_code:<code>` for a close a decision-input
    /// producer asked for ([`Injected::closes`]).
    pub evidence_refs: Vec<String>,
}

/// What a deploy's universe diff file (`bytes`) says to a runner booted on the shadow config
/// `booted_sha256` (`Runner::universe_refresh_pending`): `None` when it pins that config;
/// otherwise the pending refresh — when deployed and how many instruments it adds and removes;
/// `Err` when the file is not a diff.
fn pending_refresh(
    bytes: &[u8],
    booted_sha256: &str,
) -> std::result::Result<Option<String>, String> {
    let diff: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let pinned = diff["shadow_config_sha256"]
        .as_str()
        .ok_or("no shadow_config_sha256")?;
    if pinned == booted_sha256 {
        return Ok(None);
    }
    let count = |key: &str| diff[key].as_array().map_or(0, Vec::len);
    Ok(Some(format!(
        "deployed {} resolves +{} -{} instrument(s) into shadow config {pinned}; this runner \
         booted on {booted_sha256} and trades the previous list until a restart takes it",
        diff["deployed_at"].as_str().unwrap_or("?"),
        count("added"),
        count("removed"),
    )))
}

/// The deployment's universe as the runner booted on it, and where a morning refresh leaves its
/// diff (C1-4, lead 46 2026-10-13, option (B): `deploy init` re-resolved before the morning
/// restart, `deploy::UNIVERSE_DIFF_FILE` beside the shadow config).
#[derive(Clone, Debug)]
pub struct UniverseRefresh {
    /// Per market, the session the deploy resolved its universe through (`shadow_config.v1`
    /// `runner.universe_as_of`).
    /// Keyed by market code (`MarketId` is not `Ord`).
    pub as_of: BTreeMap<&'static str, NaiveDate>,
    /// The diff file of the latest `deploy init` beside the shadow config.
    pub diff_file: std::path::PathBuf,
    /// The digest of the shadow config this runner booted on.
    pub booted_sha256: String,
}

/// The ranking lists a tick read (`ranks.rs`), as reported.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct RankReading {
    /// The market of the lists.
    pub market: MarketId,
    /// The book, its members the runner's universe of the market.
    pub book: super::ranks::RankBook,
    /// The members the lists named outside the runner's universe, each with
    /// its cause (`ranks::outside_cause`): never discovered. The runner reads
    /// no instrument class (ETF, ETN, …) and no lake presence, so the cause
    /// is what its daily feeds, views and benchmarks say.
    pub outside_universe: Vec<super::ranks::OutsideUniverse>,
}

pub use super::plan::TRUTH_HOLD_NS;

/// One trigger held for fresh broker truth or a usable quote
/// ([`Runner::hold_for_truth`]).
#[derive(Clone, Debug)]
struct TruthHold {
    /// The draft as the scan made it.
    draft: EntryIntentDraft,
    /// The decision instant of the first refusal held.
    since_ns: i64,
    /// The gate state it waits in (`HeldTruth`, `HeldQuote`).
    state: GateState,
    /// The newest view of the instrument the draft was judged on: a tick
    /// that brings none judges it on this one (its facts), never on none.
    view: Option<TruthView>,
}

/// Why a held trigger went back to `WATCH` without a refusal row of its own
/// ([`Runner::hold_for_truth`], [`Runner::end_unjudged_holds`]): the planner
/// skipped it as no longer that trigger, or no Shadow batch judged it.
pub const TRUTH_HOLD_ENDED: &str = "TRUTH_HOLD_ENDED";

/// Why a trigger a deciding tick left neither ordered, released nor held went back to `WATCH`
/// ([`Runner::release_stranded_triggers`]; `WAVE2_CONTRACT` §6 at every deciding tick, not only
/// the boot's `TRIGGER_UNPLANNED_AT_RESTART`).
pub const TRIGGER_UNPLANNED: &str = "CANDIDATE_TRIGGER_UNPLANNED";

/// What one tick did.
#[derive(Clone, Debug)]
pub struct TickReport {
    /// The tick's instant.
    pub now: Time,
    /// The committed tick's number; `None` when nothing was committed.
    pub tick_seq: Option<u64>,
    /// The tick ran exits first (a refusal before it).
    pub exits_first: bool,
    /// Market inputs applied to common truth.
    pub inputs: usize,
    /// Facts the host derived from them and published into common truth.
    pub derived: usize,
    /// Views drained, the derived facts' included.
    pub views: usize,
    /// The boot's views decided on with the tick's own (module doc, "Boot"
    /// step 6); 0 at every tick but the first that decides.
    pub boot_views: usize,
    /// The scenario follow-up's views handed to the discovery planner only
    /// (module doc, "Scenario follow-up").
    pub followup_views: usize,
    /// Triggers held `TRIGGERED` after the tick, waiting for fresh broker
    /// truth ([`TRUTH_HOLD_NS`]): judged again next tick, no row yet.
    pub truth_holds: usize,
    /// The triggers this deciding tick left neither ordered, released nor held, sent back to
    /// `WATCH` under [`TRIGGER_UNPLANNED`] ([`Runner::release_stranded_triggers`]).
    pub triggers_unplanned: Vec<String>,
    /// Ready candidates parked below the grade floor this tick (`Runner::park_below_grade_floor`).
    pub grade_parked: usize,
    /// The planning pass of each market in its entry window this tick (FIX-1021 A3,
    /// `runner/resting.rs`): its resting seats, its planned scenarios, its drafts.
    pub resting: Vec<RestingPass>,
    /// A restated daily feed still held facts due at the boot's instant after
    /// this tick's inputs: the tick decided nothing (module doc, "Boot" step
    /// 6).
    pub catching_up: bool,
    /// Bars the bar store refused (a capacity nobody declared and a daily bar
    /// without its calendar are not counted).
    pub bar_refusals: usize,
    /// Scan outputs.
    pub scan_outputs: usize,
    /// Every input the tick took, in the order it was applied: the source's name, the source's
    /// ordinal of it (`None` for the backlog and the calendar) and the input — what a journal
    /// recorded before generation 29; reported, never stored.
    pub applied: Vec<(String, Option<u64>, RuntimeInput)>,
    /// No-trade records the tick decided (`no_trade_rows`'s length).
    pub no_trades: usize,
    /// The no-trade records the tick decided, in decision order: reported, never stored (runtime
    /// generation 29 keeps no no-trade row — FIX-1025 B7).
    pub no_trade_rows: Vec<NoTradeRecord>,
    /// The planner's decision links of the tick — each planned draft's own links (its trigger's
    /// `ENTRY_PM_INTENT` among them), then each batch's `CAPITAL_DECISION` and `ORDER_INTENT`
    /// links, its starters' too, in issuance order, each once: reported, never stored
    /// (runtime generation 29 keeps no decision tape — FIX-1025 B4/B7). What a sized request's
    /// numbers were (`plan.rs` "Tape links") is read here.
    pub plan_links: Vec<stock_runtime::tape::TapeLink>,
    /// Entry plans in the commit.
    pub entries: usize,
    /// Exit plans in the commit.
    pub exits: usize,
    /// Cancels in the commit.
    pub cancels: usize,
    /// Management holds.
    pub holds: usize,
    /// Management escalations.
    pub escalations: Vec<Escalation>,
    /// Account -> instrument -> why adds hold in this tick's management (the gates'
    /// `add_blocks`: disclosure, designation, paper list, capital actions — LIVE-12);
    /// accounts without one are absent.
    pub add_blocks: BTreeMap<String, BTreeMap<String, String>>,
    /// `STRATEGY.md` §4-1 `FOCUS_ENTER` / `FOCUS_EXIT` of the tick's lots
    /// (the zones a lot is in also persist in its sidecar).
    pub focus: Vec<FocusNote>,
    /// Lots closed.
    pub closed: Vec<String>,
    /// Candidates closed.
    pub candidates_closed: Vec<ClosedCandidate>,
    /// `STRATEGY.md` §4-1 `SCENARIO_WEAKENED` of the tick (`scan.rs`
    /// "Weakening"): each also a tape link of the commit.
    pub weakened: Vec<CandidateId>,
    /// Intents of execution events no lot owns (`IMP-40` §18: never adopted).
    pub unowned: Vec<String>,
    /// Drafts the planner left alone.
    pub skipped: Vec<SkippedDraft>,
    /// Producer refusals, `<stage>: <code>: <message>`.
    pub refusals: Vec<String>,
    /// The commit's receipt.
    pub receipt: Option<TickReceipt>,
    /// sha256 of the tick's canonical JSON, committed or refused — without the gate preview's
    /// verdicts it carries (`DayRecords::gates`, display only), so it is the digest of what the
    /// tick decided.
    pub commit_digest: Option<String>,
    /// The host refused the tick (`HostError::Contract`): nothing was written.
    pub refused: Option<&'static str>,
    /// G3 8th audit A-1 F-C (lead 10-19): a management call of a live (real-money) account was
    /// refused this tick (`manage.*`, the caller's error) — management did not steer that
    /// account's orders, so the tick numbers no steered tick (`HostService::note_runner_tick`:
    /// the take-profit touch order's lease is not renewed on it).
    pub live_manage_refused: bool,
    /// REACTION samples, engine ns.
    pub reaction_ns: Vec<u64>,
    /// POSITION samples, engine ns.
    pub position_ns: Vec<u64>,
    /// OPS-15 stage durations of this tick, engine ns, in tick order:
    /// `tick.inputs` (①②③), `tick.accounts` (④ reads), `tick.execution`
    /// (④ events), `tick.manage` (⑤), `tick.decision_inputs` and `tick.scan`
    /// (⑥, deciding ticks), `tick.plan` (⑥½ ⑦), `tick.commit` (⑧),
    /// `tick.preview` (⑧½, ticks that preview the gates — `gate_preview.rs`),
    /// `tick.seal` (⑨). REACTION spans the first six. `local.rs` hands them
    /// to `Sampler::note_stage`. FIX-1025 D8: `tick.commit` is also told apart on the wall
    /// clock — `tick.commit.rows` (the changed candidate and position rows), `.judge_view`, and
    /// on a tick that commits `.digest` (the commit built and hashed), `.write` (the host's
    /// transaction) and `.after` (the runner taking the receipt).
    pub stage_ns: Vec<(&'static str, u64)>,
    /// FIX-1025 D8: what the tick's commit carried, by part (`candidates`, `positions`, `plans`,
    /// `cancels`, `families`, `allocations`, `holds`, `human`, `human_waits`, `judge_view`,
    /// `day_candidates`, `day_dropped`, `day_names`) — the parts it carried, none when it
    /// committed nothing.
    pub commit_rows: Vec<(&'static str, usize)>,
    /// Daily feeds the tick's probe reopened on another generation or month
    /// ([`DailyFeed`]): the source's name and the provenance of what it
    /// opened, what the universe left out of it included.
    pub daily_opened: Vec<(String, SourceProvenance)>,
    /// Broker accounts — paper or live — whose new risk this tick held
    /// `NOT_READY`, with why (module doc, "Paper accounts"; a live account
    /// plans as one): no usable broker cash, no tradable list. Their exits,
    /// and every Shadow decision, went on.
    pub account_not_ready: BTreeMap<String, String>,
    /// What a broker account's planning — paper or live — left undone this
    /// tick, account by account: a refusal's row, a skipped draft, an
    /// instrument off its tradable list. Never committed: the no-trade
    /// ledger is the candidate's, and the candidate is the Shadow account's.
    pub account_notes: Vec<AccountNote>,
    /// What step ④¾ could not take from a broker account's answer this tick (FIX-1025 A10),
    /// each when new or changed: a lot, fee or cash restatement the ledger refused
    /// (`BROKER_RESTATE_REFUSED`), or a day the broker states no fees for
    /// (`BROKER_FEES_NOT_STATED`). Records, never refusals: the tick and its exits go on.
    pub broker_notes: Vec<BrokerNote>,
    /// OVERHAUL-1103 item 1 (`runner/entry_atr.rs`): each held lot whose entry froze no daily
    /// ATR and whose ATR this tick could not freeze either — `<position id> (<instrument>, entry
    /// <date>): <why>` (too few sessions before the entry, no lane). Once a process a lot; a
    /// record, never a refusal: the lot keeps holding `EXT_ATR_UNKNOWN`.
    pub entry_atr_unfilled: Vec<String>,
    /// OVERHAUL-1103 O-17: each open lot whose next announced earnings event reacts within
    /// `stock_strategy::playbook::earnings::HELD_LOOKAHEAD_SESSIONS` (`LOT_EARNINGS_AHEAD{date,
    /// hour}`, the tick line states each once a lot and event). No sell logic reads it.
    pub lot_earnings: Vec<LotEarnings>,
    /// The KR §2 universe floors computed since the last report
    /// (`universe_gate.rs`, `liquidity_floor.rs`): one per month anchor and
    /// knowable reference rows, with its lineage — the fixed fallback's
    /// reason included. The X-1 floor is not this one since 2026-10-05
    /// ([`TickReport::x1_floors`]).
    pub liquidity_floors: Vec<KrFloorReading>,
    /// The discoveries the §2 universe gates left out this tick — KR
    /// (`universe_gate.rs`) and US (`us_universe_gate.rs`) — each with why.
    pub universe_excluded: Vec<UniverseExclusion>,
    /// The HOT watch claims (`SETUP_WATCH` from a `D1` WATCH pair, `RANK_SURGE` from a ranking
    /// list) the same gates refused this tick ([`Runner::judge_watch`]): code
    /// [`WATCH_UNIVERSE_EXCLUDED`], `strategy` the claim's source, `detail` `<gate code>:<what was
    /// read>`. Reported once per instrument and session; such a name takes no watch slot.
    pub watch_excluded: Vec<UniverseExclusion>,
    /// The KRX ranking lists the tick's discovery read, when their newest
    /// snapshot moved since the last report (`ranks.rs`; the intraday momentum
    /// rule's source, its listings' values recorded verbatim — STR-32 §3).
    pub ranks: Vec<RankReading>,
    /// The instruments the tick's discovery read a `STRUCTURE.SETUPS` fact of
    /// below `HEALTHY` (lead 46, 2026-10-12): the planner reads such a fact as
    /// unknown and decides nothing on it, which was said nowhere
    /// ([`SetupsNotHealthy`]; observation `SETUPS_NOT_HEALTHY`).
    pub setups_not_healthy: Vec<SetupsNotHealthy>,
    /// The V2 scenarios attached this tick and what their factory decided
    /// (STR-32 WP3 (a); observation `SCENARIO_V2`).
    pub scenario_notes: Vec<super::discovery::ScenarioNote>,
    /// What the discovery planner could not use (`discovery.rs` `PlanFault`:
    /// a fact it could not read, a MOM candidate waiting on its M1 —
    /// `MOM_NO_M1_LANE`, `MOM_M1_NOT_FROM_OPEN` —, a package it does not plan
    /// for), each `(scope, code)` once per session (lead 46 2026-10-13;
    /// observation `DISCOVERY_FAULT`).
    pub discovery_faults: Vec<super::discovery::PlanFault>,
    /// The lane faults common truth applied since the last tick — a boot's
    /// warm and replay included, reported by its first tick — one per
    /// (route, instrument, kind) with how many and the first reason (SB-40
    /// (c): 10-12, the US weekly lane's PARTIAL_BATCH left no trace).
    pub lane_faults: Vec<LaneFaultNote>,
    /// Lane faults past common truth's keep bound, counted only.
    pub lane_faults_dropped: usize,
    /// The KR and US discoveries the §2 gates admitted this tick, each with the
    /// sessions its traded value was the mean of (`code` `TURNOVER_MEAN_N`,
    /// `detail` `TURNOVER_MEAN_N:<n>`; lead 46 2026-10-13 — a new listing is
    /// judged on fewer than 20; observation `UNIVERSE_ADMITTED`).
    pub universe_admitted: Vec<UniverseExclusion>,
    /// FLOW-1018 §1-1 (G2 strategy audit M11): the junk filter's verdicts of this tick at the
    /// discoveries' and the watch list's gates — `(market, session, instrument, class)`
    /// (`junk_filter::census_class`) — folded into the runner's day census after the commit
    /// ([`Runner::fold_junk_census`]); emptied there.
    pub junk_judged: Vec<(MarketId, NaiveDate, String, &'static str)>,
    /// The day health of each market whose junk census moved this tick (M11; observation
    /// `JUNK_HEALTH`): the run's state — `OK` or the leading cause when half the verdicts judged
    /// no rule — and the counts.
    pub junk_health: Vec<super::junk_filter::JunkHealth>,
    /// The late judgments this tick found (`latency.rs`, observation `JUDGE_LAG`).
    pub judge_lags: Vec<super::latency::JudgeLag>,
    /// The committed entries' three instants (`latency.rs`, observation `ENTRY_LATENCY`).
    pub entry_latencies: Vec<super::latency::EntryLatency>,
    /// The KR sessions' X-1 floor readings computed since the last report
    /// (`regular_sessions.rs`): one per session, its basis and what it read,
    /// or why it is not ready.
    pub x1_floors: Vec<KrX1Reading>,
    /// The session inputs set since the last report (`derive.rs` "Session
    /// activity"): per instrument and session, the RVOL baseline read and a
    /// US instrument's X-1 floor, or why not.
    pub session_inputs: Vec<SessionInputsRecord>,
    /// What the regular-session book read at the probes since the last
    /// report, per market.
    pub regular_sessions: Vec<(MarketId, RegularReadReport)>,
    /// The gate preview of this tick (`gate_preview.rs`): what the planner
    /// would make of each candidate waiting for its entry if it triggered
    /// now, for the Shadow account of its market — after the commit, never in
    /// it. `None` = the tick did not preview (off, not due, not deciding, or
    /// its commit refused); else the whole set at the tick's instant.
    pub gate_preview: Option<Vec<GatePreview>>,
}

/// One instrument-session's inputs as set ([`TickReport::session_inputs`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionInputsRecord {
    pub instrument: String,
    pub market: MarketId,
    pub session: NaiveDate,
    /// The instant they are as knowable at: the session's regular open.
    pub cutoff_ns: i64,
    pub baseline: RvolBaseline,
    /// A US instrument's X-1 floor; a KR session's is its
    /// [`TickReport::x1_floors`] reading.
    pub floor: Option<X1Floor>,
}

/// One system lot's run of guarded broker answers stating other than its shares
/// ([`Runner::diverged_lots`], 정민님 2026-11-03).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Diverged {
    /// The run's first answer (its `observed_at_ns`).
    first_at_ns: Option<i64>,
    /// The last answer counted (its `observed_at_ns`).
    last_at_ns: Option<i64>,
    /// Distinct answers in a row.
    answers: u32,
    /// `LOT_BROKER_QTY_DIVERGED` went out this episode.
    escalated: bool,
}

/// One thing step ④¾ could not take from a broker account's answer
/// ([`TickReport::broker_notes`]; logged on the `SHADOW_RUNNER_TICK` line,
/// `shadow_config::runner_log`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BrokerNote {
    /// The account.
    pub account_id: String,
    /// `BROKER_RESTATE_REFUSED`, `BROKER_FEES_NOT_STATED` or `BROKER_TOTAL_NOT_STATED` (no
    /// session row, `lot_notes.rs`).
    pub code: &'static str,
    /// What, and why.
    pub detail: String,
}

/// One thing a broker account's planning — paper or live — left undone
/// ([`TickReport::account_notes`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountNote {
    /// The account.
    pub account_id: String,
    /// The candidate.
    pub candidate_id: String,
    /// `NOT_TRADABLE` (off the account's tradable list), `NO_TRADE` (the
    /// planner refused it; `detail` = the row's reasons), `SKIPPED` (the
    /// planner left it alone), `PLAN_REFUSED` (the account's batch broke the
    /// planner's contract).
    pub code: &'static str,
    /// What was said.
    pub detail: String,
}

impl TickReport {
    fn new(now: Time, exits_first: bool) -> TickReport {
        TickReport {
            now,
            tick_seq: None,
            exits_first,
            inputs: 0,
            derived: 0,
            views: 0,
            boot_views: 0,
            followup_views: 0,
            truth_holds: 0,
            triggers_unplanned: Vec::new(),
            grade_parked: 0,
            resting: Vec::new(),
            catching_up: false,
            bar_refusals: 0,
            scan_outputs: 0,
            applied: Vec::new(),
            no_trades: 0,
            no_trade_rows: Vec::new(),
            plan_links: Vec::new(),
            entries: 0,
            exits: 0,
            cancels: 0,
            holds: 0,
            escalations: Vec::new(),
            add_blocks: BTreeMap::new(),
            focus: Vec::new(),
            closed: Vec::new(),
            candidates_closed: Vec::new(),
            weakened: Vec::new(),
            unowned: Vec::new(),
            skipped: Vec::new(),
            refusals: Vec::new(),
            live_manage_refused: false,
            receipt: None,
            commit_digest: None,
            refused: None,
            reaction_ns: Vec::new(),
            position_ns: Vec::new(),
            stage_ns: Vec::new(),
            commit_rows: Vec::new(),
            daily_opened: Vec::new(),
            account_not_ready: BTreeMap::new(),
            account_notes: Vec::new(),
            broker_notes: Vec::new(),
            entry_atr_unfilled: Vec::new(),
            lot_earnings: Vec::new(),
            liquidity_floors: Vec::new(),
            universe_excluded: Vec::new(),
            watch_excluded: Vec::new(),
            ranks: Vec::new(),
            setups_not_healthy: Vec::new(),
            scenario_notes: Vec::new(),
            discovery_faults: Vec::new(),
            lane_faults: Vec::new(),
            lane_faults_dropped: 0,
            universe_admitted: Vec::new(),
            junk_judged: Vec::new(),
            junk_health: Vec::new(),
            judge_lags: Vec::new(),
            entry_latencies: Vec::new(),
            x1_floors: Vec::new(),
            session_inputs: Vec::new(),
            regular_sessions: Vec::new(),
            gate_preview: None,
        }
    }

    fn refuse(&mut self, stage: &str, code: &str, error: impl core::fmt::Display) {
        self.refusals.push(format!("{stage}: {code}: {error}"));
    }

    fn account_note(
        &mut self,
        account_id: &str,
        candidate: &CandidateId,
        code: &'static str,
        detail: impl Into<String>,
    ) {
        self.account_notes.push(AccountNote {
            account_id: account_id.to_owned(),
            candidate_id: candidate.as_str().to_owned(),
            code,
            detail: detail.into(),
        });
    }
}

// ── the tick's inputs ────────────────────────────────────────────────────────

/// One input as the tick applied it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journaled {
    source: String,
    /// The source's ordinal of it; `None` for the backlog and the calendar.
    index: Option<u64>,
    input: RuntimeInput,
    outcome: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
enum Outcome {
    Applied,
    /// The queue handed facts back; they went to the backlog.
    Backpressured {
        returned: usize,
    },
    /// Common truth refused the input.
    Refused {
        reason: String,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InjectedWire {
    signals: Vec<SignalWire>,
    scenarios: Vec<ScenarioWire>,
    families: Vec<FamilyFact>,
    closes: Vec<CloseWire>,
    /// Scenario revisions (TRADING-PIPELINE §7-3); absent from a journal line written
    /// before them, or with none — an older binary refuses a line that carries them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    revisions: Vec<ScenarioWire>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignalWire {
    strategy_id: String,
    instrument_id: InstrumentId,
    structural_scope: String,
    horizon: Horizon,
    at: Pit4,
}

impl SignalWire {
    fn into_kernel(self) -> std::result::Result<(DiscoverySignal, String), String> {
        let signal = DiscoverySignal::new(
            self.instrument_id,
            self.structural_scope,
            self.horizon,
            self.at,
        )
        .map_err(|error| error.to_string())?;
        Ok((signal, self.strategy_id))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioWire {
    candidate_id: CandidateId,
    scenario_id: String,
    entry_price: Fixed,
    stop_price: Option<Fixed>,
    target_price: Option<Fixed>,
    expiry_at_ns: i64,
    /// The scenario's structural level; absent from a line or a carry written
    /// before it existed, and from one whose scenario states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    structure_floor: Option<Fixed>,
    /// STR-32 `PB-PULL`'s legs, `PB-MOM`'s anchor bar and a support scenario (TRADING-PIPELINE
    /// §7-3): a replay rebuilds the scenario the tick attached or revised, so they ride on the
    /// line too. Absent when absent, so every line written before them reads as it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ladder_legs: Vec<Fixed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor_observed_at_ns: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    support: Option<stock_domain::scenario::SupportRevision>,
    at: Pit4,
}

impl ScenarioWire {
    fn of((candidate, facts, at): &(CandidateId, ScenarioFacts, Pit4)) -> ScenarioWire {
        ScenarioWire {
            candidate_id: candidate.clone(),
            scenario_id: facts.scenario_id.clone(),
            entry_price: facts.entry_price,
            stop_price: facts.stop_price,
            target_price: facts.target_price,
            expiry_at_ns: facts.expiry_at_ns,
            structure_floor: facts.structure_floor,
            ladder_legs: facts.ladder_legs.clone(),
            anchor_observed_at_ns: facts.anchor_observed_at_ns,
            support: facts.support.clone(),
            at: *at,
        }
    }

    fn into_kernel(self) -> (CandidateId, ScenarioFacts, Pit4) {
        (
            self.candidate_id,
            ScenarioFacts {
                scenario_id: self.scenario_id,
                entry_price: self.entry_price,
                stop_price: self.stop_price,
                target_price: self.target_price,
                expiry_at_ns: self.expiry_at_ns,
                structure_floor: self.structure_floor,
                ladder_legs: self.ladder_legs,
                anchor_observed_at_ns: self.anchor_observed_at_ns,
                support: self.support,
            },
            self.at,
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CloseWire {
    candidate_id: CandidateId,
    why: CandidateTerminalReason,
    code: String,
}

impl InjectedWire {
    fn of(injected: &Injected) -> InjectedWire {
        InjectedWire {
            signals: injected
                .signals
                .iter()
                .map(|(signal, strategy)| SignalWire {
                    strategy_id: strategy.clone(),
                    instrument_id: signal.instrument_id().clone(),
                    structural_scope: signal.structural_scope().to_owned(),
                    horizon: signal.horizon(),
                    at: signal.at(),
                })
                .collect(),
            scenarios: injected
                .scenario_facts
                .iter()
                .map(ScenarioWire::of)
                .collect(),
            revisions: injected
                .scenario_revisions
                .iter()
                .map(ScenarioWire::of)
                .collect(),
            families: injected.families.clone(),
            closes: injected
                .closes
                .iter()
                .map(|(candidate, why, code)| CloseWire {
                    candidate_id: candidate.clone(),
                    why: *why,
                    code: code.clone(),
                })
                .collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.signals.is_empty()
            && self.scenarios.is_empty()
            && self.families.is_empty()
            && self.closes.is_empty()
            && self.revisions.is_empty()
    }

    fn into_kernel(self) -> Result<Injected> {
        let mut injected = Injected::default();
        for signal in self.signals {
            injected
                .signals
                .push(signal.into_kernel().map_err(HostError::Composition)?);
        }
        injected.scenario_facts = self
            .scenarios
            .into_iter()
            .map(ScenarioWire::into_kernel)
            .collect();
        injected.scenario_revisions = self
            .revisions
            .into_iter()
            .map(ScenarioWire::into_kernel)
            .collect();
        injected.families = self.families;
        injected.closes = self
            .closes
            .into_iter()
            .map(|close| (close.candidate_id, close.why, close.code))
            .collect();
        Ok(injected)
    }
}

// ── internal state ───────────────────────────────────────────────────────────

/// A slot's source: bytes pinned when it was opened (a lake feed, a daily
/// feed's month, a named source), or a tail that reads what is committed as
/// it goes.
enum Feed {
    Pinned(Box<dyn MarketSource>),
    Tail(Box<LakeTailSource>),
}

impl MarketSource for Feed {
    fn next(&mut self, upto: Time) -> std::result::Result<Option<RuntimeInput>, SourceError> {
        match self {
            Feed::Pinned(source) => source.next(upto),
            Feed::Tail(tail) => tail.next(upto),
        }
    }

    fn provenance(&self) -> SourceProvenance {
        match self {
            Feed::Pinned(source) => source.provenance(),
            Feed::Tail(tail) => tail.provenance(),
        }
    }
}

/// One market source and its cursor.
struct Slot {
    source: Feed,
    /// Inputs taken from those bytes: applied, or skipped by a splice.
    next: u64,
    /// The next input, taken from the source and not applied yet; applied
    /// once due ([`input_instant`] at or before the tick).
    head: Option<RuntimeInput>,
    /// The latest `available_at_ns` of a fact applied under this name.
    watermark_ns: Option<i64>,
    /// A daily feed: what it is reopened from.
    daily: Option<DailySlot>,
}

/// The partition and generation a daily feed reads.
struct DailySlot {
    feed: DailyFeed,
    partition: String,
    generation: u64,
    /// The preceding month's boot source stays pinned; only the active feed
    /// follows new generations and rolls into the next month.
    follows: bool,
}

/// A session of one market.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Session {
    pub(super) date: NaiveDate,
    open_ns: i64,
    close_ns: i64,
    /// The first minute at or after the close outside every matching phase.
    over_ns: i64,
}

/// Every `STRUCTURE.CONFLUENCE` band of `view` (`in_*`, `sup<k>_*`,
/// `res<k>_*`, k = 1..5) as `(lo, hi, evidence_n, timeframes)` — the
/// timeframes counted from its `*_tfs` code (`W1+D1+H1` = 3); a band missing
/// a key is left out. `Err` = no healthy fact.
fn confluence_zones(view: &TruthView) -> std::result::Result<Vec<super::plan::Zone>, &'static str> {
    let id = CapabilityId("STRUCTURE.CONFLUENCE".to_owned());
    let healthy = view
        .capabilities
        .get(&id)
        .is_some_and(|state| state.quality == Quality::Healthy);
    let Some(fact) = view.facts.get(&id).filter(|_| healthy) else {
        return Err("NO_CONFLUENCE_FACT");
    };
    let mut prefixes = vec!["in".to_owned()];
    for k in 1..=5 {
        prefixes.push(format!("sup{k}"));
        prefixes.push(format!("res{k}"));
    }
    Ok(prefixes
        .iter()
        .filter_map(|prefix| {
            let value = |field: &str| fact.values.get(&format!("{prefix}_{field}")).copied();
            let (lo, hi, evidence) = (value("lo")?, value("hi")?, value("evidence_n")?);
            let tfs = fact
                .codes
                .get(&format!("{prefix}_tfs"))
                .map_or(0, |tfs| tfs.split('+').filter(|tf| !tf.is_empty()).count());
            // af publishes no hold for the band holding the price (it has no side): PB-PULL
            // buys it as a support, so its hold is the kernel's over the pressure down.
            let hold = if prefix == "in" {
                value("strength").and_then(|strength| {
                    stock_data::structure::level_engine::hold_score(
                        stock_data::bar::to_f64(strength),
                        fact.values
                            .get(super::derive::HOLD_PRESSURE_DOWN)
                            .map(|pressure| stock_data::bar::to_f64(*pressure)),
                    )
                })
            } else {
                value("hold").map(stock_data::bar::to_f64)
            };
            Some((
                lo,
                hi,
                u32::try_from(evidence.raw()).ok()?,
                u32::try_from(tfs).ok()?,
                hold.ok_or("HOLD_PRESSURE_UNSTATED"),
                prefix == "in",
            ))
        })
        .collect())
}

/// One lane whose `STRUCTURE.SETUPS` fact the tick's discovery read below
/// `HEALTHY` ([`TickReport::setups_not_healthy`]). The fact's quality is its
/// window's worst bar's (`derive.rs`, "Setups"), so the row names that bar:
/// `detail` = `STRUCTURE.SETUPS <quality> as of <judged day>: worst bar
/// <date> <quality> (<route> r<revision>); <k>/<n> window bars below HEALTHY`
/// — the route and revision of the daily fact the bar came from (the lake's
/// row source is not visible to the runner: the revision names it there).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupsNotHealthy {
    pub instrument: String,
    pub market: MarketId,
    /// The judged day: the window's last bar's local date.
    pub session: NaiveDate,
    /// The fact's quality.
    pub quality: Quality,
    pub detail: String,
}

/// The lane faults of one (route, instrument, kind) a tick reports
/// ([`TickReport::lane_faults`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LaneFaultNote {
    pub route: String,
    pub instrument: String,
    /// The fault kind's code (`PARTIAL_BATCH`, `MALFORMED`).
    pub kind: &'static str,
    pub count: usize,
    /// The first refusal's reason.
    pub reason: String,
    pub first_at_ns: i64,
}

/// [`LaneFaultNote`]s of `faults`, in (route, instrument, kind) order.
fn lane_fault_notes(faults: Vec<super::truth::LaneFault>) -> Vec<LaneFaultNote> {
    let mut notes: BTreeMap<(String, String, &'static str), LaneFaultNote> = BTreeMap::new();
    for fault in faults {
        let kind = fault.kind.code();
        notes
            .entry((fault.route.clone(), fault.instrument.clone(), kind))
            .and_modify(|note| note.count += 1)
            .or_insert(LaneFaultNote {
                route: fault.route,
                instrument: fault.instrument,
                kind,
                count: 1,
                reason: fault.reason,
                first_at_ns: fault.at_ns,
            });
    }
    notes.into_values().collect()
}

/// The outbox room each link leaves a tick's entries after management's
/// frames (`STAGE-BOUNDARIES.md` §9-5, [`Runner::rooms`]): each link's
/// outbox is held to its own bound (`commit_tick`), so a live account's
/// entries take the live link's room and a full live outbox refuses them
/// (`OUTBOX_BACKPRESSURE`) — never the Shadow and paper accounts' tick.
struct Rooms {
    /// The primary link's: every account but a live one while the live link is
    /// open.
    primary: usize,
    /// The live link's; 0 without one.
    live: usize,
    /// The accounts whose frames travel the live link: the live accounts
    /// while it is open (`DurableExecution::link_of`).
    live_accounts: BTreeSet<String>,
}

impl Rooms {
    /// The room `account`'s entries take.
    fn of(&mut self, account: &str) -> &mut usize {
        if self.live_accounts.contains(account) {
            &mut self.live
        } else {
            &mut self.primary
        }
    }
}

/// One account and its sizing policy: its fee schedule under the
/// deployment's quote tolerance ([`RunnerConfig::quote_max_age_ns`]).
struct Account {
    key: AccountKey,
    policy: PlanPolicy,
    /// The mode its plans are handed off under: `SHADOW`, `PAPER` for a
    /// [`RunnerPaperAccount`], `LIMITED_LIVE` for a [`RunnerLiveAccount`].
    mode: ExecutionMode,
    /// A paper account's tradable list ([`RunnerPaperAccount::tradable`]);
    /// `None` for a Shadow or a live account, which trades its market's
    /// universe.
    tradable: Option<std::result::Result<BTreeSet<String>, String>>,
    /// A live account's declared caps, `(order_notional_cap, daily_new_risk_cap)`: its plans
    /// are held to them (`plan::LiveCaps`, stated each tick by `live_caps::cap_raw` — a share
    /// from the broker evaluation its venue last sent); `None` for every other account.
    live_caps: Option<(
        crate::execution::live_caps::CapRule,
        crate::execution::live_caps::CapRule,
    )>,
    /// The broker venue its orders go to: KIS 모의투자 for a paper account, the declared one
    /// for a live account; `None` for a Shadow account (no broker).
    venue: Option<stock_execution::BrokerVenue>,
}

impl Account {
    const fn is_shadow(&self) -> bool {
        matches!(self.mode, ExecutionMode::Shadow)
    }

    /// How early the account comes as its market's primary ([`primary_accounts`]): a Shadow
    /// account (research and replay rigs) first, then a paper account, then a live one.
    const fn primary_rank(&self) -> u8 {
        match self.mode {
            ExecutionMode::Shadow => 0,
            ExecutionMode::Paper => 1,
            ExecutionMode::LimitedLive => 2,
            _ => 3,
        }
    }
}

/// The daily loss limit's default, ppm of the account's last close (owner 2026-10-21: 10 %).
pub const DAILY_LOSS_LIMIT_PPM: i64 = 100_000;

/// The new-risk reason of an account held by its daily loss limit ([`Runner::daily_loss_hold`]).
pub const DAILY_LOSS_LIMIT: &str = "DAILY_LOSS_LIMIT";

/// A decimal string (`"14982.4492"`, `"-3.5"`) as a raw value at `scale`; `None` for anything
/// else or digits past the scale.
fn decimal_at_scale(text: &str, scale: u8) -> Option<i128> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > usize::from(scale)
    {
        return None;
    }
    let mut raw: i128 = whole.parse().ok()?;
    for _ in 0..scale {
        raw = raw.checked_mul(10)?;
    }
    let mut part: i128 = if fraction.is_empty() {
        0
    } else {
        fraction.parse().ok()?
    };
    for _ in fraction.len()..usize::from(scale) {
        part = part.checked_mul(10)?;
    }
    let value = raw.checked_add(part)?;
    Some(if negative { -value } else { value })
}

/// The why_not marker of a candidate whose order was a retired account's
/// ([`Runner::retire_orphans`]).
pub const ACCOUNT_RETIRED: &str = "CANDIDATE_ACCOUNT_RETIRED";

/// The why_not marker of a candidate closed at the boot because its instrument is in no daily
/// feed's universe — the deployment's instrument map left it out ([`Runner::retire_unmapped`]).
pub const INSTRUMENT_UNMAPPED: &str = "CANDIDATE_INSTRUMENT_UNMAPPED";

/// Whether every market in `traded` has a daily feed naming its universe (`fed`) — none traded is
/// none fed ([`Runner::retire_unmapped`]).
fn every_market_fed(traded: &[MarketId], fed: &[MarketId]) -> bool {
    !traded.is_empty() && traded.iter().all(|market| fed.contains(market))
}

/// The open candidates [`Runner::retire_unmapped`] closes, in registry order, each with whether
/// it has an entry machine (only such a record carries a why_not): an instrument `universe` does
/// not name, no live lot in `held`, and nothing in flight — no entry yet, `WATCH` or `ARMED`. A
/// `TRIGGERED`, `ORDER_PENDING` or `ACTIVE` one is left to the machines that own those states.
fn unmapped_candidates(
    registry: &CandidateRegistry,
    universe: &BTreeSet<String>,
    held: &BTreeSet<String>,
) -> Vec<(CandidateId, bool)> {
    registry
        .iter()
        .filter(|record| {
            record.is_open()
                && !universe.contains(record.id().instrument_id())
                && !held.contains(record.id().as_str())
        })
        .filter_map(|record| match record.entry() {
            None => Some((record.id().clone(), false)),
            Some(EntryState::Watch | EntryState::Armed) => Some((record.id().clone(), true)),
            Some(_) => None,
        })
        .collect()
}

/// Each market's primary account (owner 2026-10-21: Shadow removed from the deployment — the
/// market's paper account is its book): the account the scan's triggers go on, whose orders and
/// fills move the candidates, whose held lots management judges on the market's marks, and the
/// gate preview reads. The first account of the market's lowest [`Account::primary_rank`].
/// Every other account of the market plans the same triggers beside it and moves no candidate.
fn primary_accounts(accounts: &[Account]) -> BTreeSet<String> {
    let mut best: BTreeMap<&'static str, (u8, &str)> = BTreeMap::new();
    for account in accounts {
        let rank = account.primary_rank();
        let held = best
            .entry(account.key.market().code())
            .or_insert((rank, account.key.account_id()));
        if rank < held.0 {
            *held = (rank, account.key.account_id());
        }
    }
    best.into_values().map(|(_, id)| id.to_owned()).collect()
}

/// One account's reads of this tick: one snapshot for the planner, the gates
/// and the plans' expected revision.
///
/// A paper account's `view` states as free cash the lesser of its ledger's
/// and its broker's orderable cash (module doc, "Paper accounts"): the
/// denominator its sizing and its gates read.
struct AccountRead {
    key: AccountKey,
    policy: PlanPolicy,
    view: CapitalView,
    lots: Vec<OpenLot>,
    mode: ExecutionMode,
    /// `Err(why)` = the account's new risk is `NOT_READY` this tick (a paper
    /// account without usable broker cash or tradable list, a live account
    /// OFF — `LIVE_OFF`, audit #3 LOW-4, named whatever its cash); a Shadow
    /// account's is always `Ok`.
    new_risk: std::result::Result<(), String>,
    /// D-7: the account's venue answers — a Shadow account's always; a broker
    /// account's while its broker cash is usable (a tradable list not yet known
    /// is not the venue's) — what a refused protective sell waits on
    /// (`AccountGates::order_capable`). OFF stops new risk, never this.
    order_capable: bool,
    /// [`Account::venue`].
    venue: Option<stock_execution::BrokerVenue>,
    /// The account is its market's primary ([`primary_accounts`]).
    primary: bool,
    /// The open lots' plan reservation ([`plan_reserve`]): already moved from `view`'s free
    /// cash to its hard reservations.
    funding: PlanFunding,
    /// [`FundingStated::ledger_cash`]: why a broker account's free cash is its ledger's this
    /// tick ([`paper_cash`] refused the broker's), `None` when it is its cash truth.
    ledger_cash: Option<String>,
    /// The instant the account's broker reads were judged at (`reads_instant`, OVERHAUL-1103
    /// item 2): the tick's instant or a later sample taken after the reads it received.
    reads_at_ns: i64,
}

/// When an account's plan reservation was last stated ([`Runner::plan_funding_stated`]) and
/// on what cash — for a reader beside the runner (`shadow_config::RunnerPaper`'s status file,
/// owner 2026-10-28 "추매위해 남겨둔 금액 … 여유 금액"). No decision reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FundingStated {
    /// The instant the tick read the accounts at (wall ns).
    pub at_ns: i64,
    /// `None` = the cash judged is the account's cash truth: a broker account's broker
    /// orderable cash less the buys it sent after that answer ([`paper_cash`]), a Shadow
    /// account's ledger. `Some(why)` = a broker account whose broker cash was not usable this
    /// tick (its new risk `NOT_READY`): the cash judged is its ledger's.
    pub ledger_cash: Option<String>,
}

impl AccountRead {
    const fn is_shadow(&self) -> bool {
        matches!(self.mode, ExecutionMode::Shadow)
    }
}

/// A Shadow account the gate preview judges its market's waiting candidates
/// for (`gate_preview.rs`), taken before the commit takes the tick's plans.
struct PreviewAccount {
    account: String,
    market: MarketId,
    /// The account's view less the reservations of this tick's exits and
    /// entries — what the next tick's planner starts from — or why it could
    /// not be formed.
    view: std::result::Result<CapitalView, String>,
    policy: PlanPolicy,
    mode: ExecutionMode,
}

/// The gate preview's own state (`gate_preview.rs`): no decision reads it.
struct GatePreviewState {
    /// The least interval between previews, on the tick's instant (unix ns).
    every_ns: i64,
    /// The preview's own reader of the book: its caches are never the
    /// decisions' (`quotes.rs` `LakeQuotes` keeps every instrument it was
    /// asked about for the day and rebuilds them all when a generation
    /// moves).
    quotes: Box<dyn QuoteSource>,
    /// The instant the preview last ran.
    at_ns: Option<i64>,
    /// Each (account, candidate)'s last judged preview: what a run that
    /// judges others carries (`gate_preview.rs`, "At most so many a run").
    last: BTreeMap<(String, String), GatePreview>,
}

/// A Shadow account of a preview run: the account, its planner account built
/// once (`Runner::preview_one`) or why not, and its lots by pair scope.
type PreviewAccountRead<'a> = (
    &'a PreviewAccount,
    std::result::Result<PlanAccount, String>,
    BTreeMap<String, u32>,
);

/// One preview run's reads beside the runner's (`Runner::preview_gates`).
struct PreviewRun<'a> {
    /// The tick's decision instant.
    at: Pit4,
    /// The tick's last view of each instrument.
    views: BTreeMap<&'a str, &'a TruthView>,
    /// The preview's own reader of the book.
    quotes: &'a mut dyn QuoteSource,
    /// Each account of the run.
    accounts: Vec<PreviewAccountRead<'a>>,
    /// The scan's package readiness on an instrument's view, by instrument.
    readiness: BTreeMap<String, Vec<PackageReadiness>>,
}

/// The Shadow accounts of `reads` as this tick's plans leave them, for the
/// gate preview (`gate_preview.rs`, "The account as this tick left it").
fn preview_accounts(reads: &[AccountRead], gathered: &Gathered) -> Vec<PreviewAccount> {
    reads
        .iter()
        .filter(|read| read.primary)
        .map(|read| PreviewAccount {
            account: read.key.account_id().to_owned(),
            market: read.key.market(),
            view: spent(&read.view, &gathered.exits)
                .and_then(|view| spent(&view, &gathered.entries))
                .map_err(|error| error.to_string()),
            policy: read.policy.clone(),
            mode: read.mode,
        })
        .collect()
}

/// What one tick commits, gathered as the producers answer.
#[derive(Default)]
struct Gathered {
    no_trades: Vec<NoTradeRecord>,
    /// Management holds, in output order (`manage_hold_record`).
    holds: Vec<HoldRecord>,
    families: Vec<FamilyFact>,
    allocations: Vec<AllocationCommit>,
    positions: BTreeSet<String>,
    exits: Vec<ExecutionPlan>,
    entries: Vec<ExecutionPlan>,
    cancels: Vec<CancelRequest>,
    /// Lots a management plan was decided for.
    planned_lots: BTreeSet<String>,
    /// A person's order handoffs this tick resolves (§9-3), written with its commit.
    human: Vec<HumanResolution>,
    /// What a person's held-back order handoffs wait on, and their protective handoffs whose sell
    /// was refused, where it changed this tick (lead 6e 10-15), written with its commit.
    human_waits: Vec<HumanWait>,
    /// The held lots whose `judge_view` statement changed this tick (generation 26, design
    /// §14-2), written with its commit ([`Runner::judge_view_changes`]).
    judge_view: Vec<JudgeViewSubject>,
    /// What management said of its lots this tick (`ManageBatch::notes`, FIX-1025 B4), written
    /// with its commit (`lot_note`).
    lot_notes: Vec<super::manage::LotNoteDraft>,
    /// The scan's instants no other fact keeps — an arm, a scenario revision (`alert_event`,
    /// FIX-1025 E10) — written with its commit; a refused commit restores the scan, and they go
    /// with it.
    alerts: Vec<stock_domain::sqlite::day_records::AlertEvent>,
}

/// What became of a person's `NEW_ENTRY` at a deciding tick ([`Runner::place_entry`]).
enum Placing {
    /// Resolved: `ISSUED`, or `REFUSED` with its code.
    Resolved(HumanResolution),
    /// Held back, its TTL permitting, by what clears by itself (lead 6e 10-15) — the clock
    /// blocking new risk, the account's new risk not ready, its link taking no frame: the
    /// refusal it would be were the TTL to run out still waiting.
    Waits(super::human::HumanRefusal),
}

/// What of `read`'s account holds a person's new risk on `instrument` back at `now_ns` (§9-3,
/// lead 6e 10-15), and whether it waits. A brake a person must lift refuses at once and is named
/// first, whatever else holds: a kill or a scoped kill, a pause, a drain
/// ([`super::human::account_block`]), the account `LIVE_OFF`. One that clears by itself waits:
/// the clock, then the account's new risk not ready otherwise (its broker cash, its tradable
/// list), then the instrument's broker truth not `MATCHED` and valid (audit #4 HIGH-1, 10-15:
/// `NEW_RISK_NOT_READY: TRUTH_…` in [`super::plan::truth_condition`]'s words). The commit admits
/// a buy only on that truth, as the planner holds an automatic entry for it, so an order placed
/// without it would have the whole tick refused; meanwhile the HOT demand claims the instrument
/// ([`Runner::human_claims`]), which has execd reconcile it.
fn human_brake(
    read: &AccountRead,
    instrument: &str,
    now_ns: i64,
) -> Option<(super::human::HumanRefusal, bool)> {
    use super::human::{
        CLOCK_BLOCKS_NEW_RISK, HUMAN_ORDER_BLOCKED, HumanRefusal, NEW_RISK_NOT_READY, account_block,
    };
    let not_ready =
        |why: &str| HumanRefusal::new(HUMAN_ORDER_BLOCKED, format!("{NEW_RISK_NOT_READY}: {why}"));
    // `account_block` names the clock last: any other brake it names is a person's.
    let block = account_block(&read.view, instrument);
    if let Some(block) = &block
        && block.cause != CLOCK_BLOCKS_NEW_RISK
    {
        return Some((block.clone(), false));
    }
    if let Err(why) = &read.new_risk
        && why.starts_with(crate::live_on::LIVE_OFF)
    {
        return Some((not_ready(why.as_str()), false));
    }
    if let Some(clock) = block {
        return Some((clock, true));
    }
    if let Err(why) = &read.new_risk {
        return Some((not_ready(why.as_str()), true));
    }
    (!read.view.fresh_instruments.contains(instrument)).then(|| {
        let why = super::plan::truth_condition(instrument, read.view.broker_truth.as_ref(), now_ns);
        (not_ready(why.as_str()), true)
    })
}

/// A person's handoff past its TTL (§9-3): `EXPIRY`, or — held back by a brake that clears by
/// itself when its TTL ran out (lead 6e 10-15, `waited`) — that brake's `REFUSED`, so the
/// receipt names the real reason.
fn timed_out(command_id: &str, position_id: String, waited: Option<&HumanWait>) -> HumanResolution {
    match waited {
        Some(wait) => HumanResolution {
            command_id: command_id.to_owned(),
            position_id,
            resolution: HumanResolutionKind::Refused,
            cause: wait.cause.clone(),
            code: Some(wait.code.clone()),
        },
        None => HumanResolution {
            command_id: command_id.to_owned(),
            position_id,
            resolution: HumanResolutionKind::Expiry,
            cause: command_id.to_owned(),
            code: None,
        },
    }
}

/// What a deciding tick made of a person's handoff ([`Placing`]), gathered for its commit: its
/// resolution, or what holds it back — stated when that changed from `waited`: its code, or its
/// cause's first two words (a cause may carry the instant it was read at).
fn placed(gathered: &mut Gathered, command_id: &str, waited: Option<&HumanWait>, placing: Placing) {
    fn head(cause: &str) -> Vec<&str> {
        cause.splitn(3, ": ").take(2).collect()
    }
    match placing {
        Placing::Resolved(resolution) => gathered.human.push(resolution),
        Placing::Waits(refusal) => {
            let changed = waited.is_none_or(|wait| {
                wait.code != refusal.code || head(&wait.cause) != head(&refusal.cause)
            });
            if changed {
                gathered.human_waits.push(HumanWait {
                    command_id: command_id.to_owned(),
                    code: refusal.code.to_owned(),
                    cause: refusal.cause,
                });
            }
        }
    }
}

/// A correction's replacement as its resolution states it (§9-3 U8, lead 6e 10-15), under the
/// correction's command on the lot its order was placed for: `ISSUED` `MODIFY_REPLACED` with
/// the new intent; any refusal `REFUSED` `MODIFY_REPLACE_REFUSED` `"<code>: <cause>"`; held back,
/// the same refusal pending.
fn replaced(placing: Placing, command_id: &str, position_id: &str) -> Placing {
    use super::human::{HumanRefusal, MODIFY_REPLACE_REFUSED, MODIFY_REPLACED};
    match placing {
        Placing::Resolved(resolution) if resolution.resolution == HumanResolutionKind::Issued => {
            Placing::Resolved(HumanResolution {
                command_id: command_id.to_owned(),
                position_id: position_id.to_owned(),
                resolution: HumanResolutionKind::Issued,
                cause: resolution.cause,
                code: Some(MODIFY_REPLACED.to_owned()),
            })
        }
        Placing::Resolved(resolution) => Placing::Resolved(HumanResolution {
            command_id: command_id.to_owned(),
            position_id: position_id.to_owned(),
            resolution: HumanResolutionKind::Refused,
            cause: format!(
                "{}: {}",
                resolution.code.as_deref().unwrap_or("REFUSED"),
                resolution.cause
            ),
            code: Some(MODIFY_REPLACE_REFUSED.to_owned()),
        }),
        Placing::Waits(refusal) => Placing::Waits(HumanRefusal::new(
            MODIFY_REPLACE_REFUSED,
            format!("{}: {}", refusal.code, refusal.cause),
        )),
    }
}

/// The live `BUY` notional `account`'s plans of this tick already take of its day's room — the
/// venue's measure (`execution::live_caps::notional`) at `scale`.
fn live_buys_taken(gathered: &Gathered, account: &str, scale: u8) -> i128 {
    gathered
        .exits
        .iter()
        .chain(&gathered.entries)
        .filter_map(|plan| {
            let intent = plan.intents.first()?;
            (intent.account().account_id() == account && intent.side() == stock_position::Side::Buy)
                .then(|| {
                    crate::execution::live_caps::notional(
                        intent.limit().unwrap_or(plan.reservation_price),
                        intent.qty(),
                        scale,
                    )
                    .unwrap_or(i128::MAX)
                })
        })
        .fold(0_i128, i128::saturating_add)
}

/// The Shadow runner (module doc).
pub struct Runner {
    accounts: Vec<Account>,
    /// The deployment's quote tolerance ([`RunnerConfig::quote_max_age_ns`]): every account's
    /// plan policy, an admitted one's too.
    quote_max_age_ns: i64,
    mode: ExecutionMode,
    active: ActiveSet,
    capabilities: CapabilityRegistry,
    composition: RuntimeComposition,
    /// The facts derived from common truth (`derive.rs`); `None` when no
    /// derived fact is declared ([`Derivations::facts`]).
    derivation: Option<Derivation>,
    queue_capacity: usize,
    bars: BarStore,
    scan: ScanRuntime,
    manage: ManageRuntime,
    /// The engine sequence cursor, and its value as last committed.
    seq: u64,
    committed_seq: u64,
    tick_seq: u64,
    sources: BTreeMap<String, Slot>,
    /// The lake root the daily feeds are reopened under.
    lake_root: Option<PathBuf>,
    /// The engine instant the daily feeds were last probed at.
    daily_probed_ns: Option<i64>,
    inputs: Box<dyn DecisionInputs>,
    quotes: Box<dyn QuoteSource>,
    /// The candidate records as last committed (or read at boot), and their
    /// row versions.
    committed: BTreeMap<String, CandidateRecordWire>,
    /// The closed candidates whose record a tick found equal to its committed row
    /// ([`changed_candidates`]): a closed record never changes again, so a tick neither
    /// restates nor compares it. Emptied whenever the scan or [`Runner::committed`] is read
    /// again ([`Runner::resync`]).
    settled_candidates: HashSet<String>,
    candidate_versions: BTreeMap<String, u64>,
    position_versions: BTreeMap<String, u64>,
    /// Each held lot's `judge_view` rows as last committed (or read at boot), by position id
    /// (generation 26, design §14-2): a tick writes a lot's rows only when what they state
    /// changes ([`Runner::judge_view_changes`]).
    judge_views: BTreeMap<String, Vec<JudgeViewRow>>,
    /// The §7-1c warn freeze the latest gates read of each open lot, by position id
    /// ([`Runner::gates`]): its `gate.freeze` row. Not carried: every tick reads it again.
    lot_freezes: BTreeMap<String, LotFreeze>,
    /// FLOW-1018 §1-3 (T1.3b): each watched candidate's preview scores (`plan::preview_card`), by
    /// candidate, with what they were computed on — computed again only when that moves
    /// ([`super::candidate_lists::ListPreview`]). Display values: not carried, refilled by the
    /// views after a restart.
    list_previews: BTreeMap<String, super::candidate_lists::ListPreview>,
    /// FLOW-1018 §1-3 (T1.3b): the preview facts ([`super::candidate_lists::PREVIEW_FACTS`]) of
    /// the latest view of each instrument with a ready candidate, with its market, by instrument
    /// — what the display pass computes the previews on, so no card is computed on the decision
    /// path ([`Runner::note_list_views`]).
    list_view_facts: BTreeMap<String, (MarketId, Sources)>,
    /// OVERHAUL-1103 O-21 (`runner/basis_moved.rs`): each instrument's price-moving corporate
    /// actions as last resolved, with the price basis stamp they were resolved at (`None` = the
    /// ledger did not read for it); resolved again when the stamp moves.
    basis_moves: BTreeMap<String, (u64, Option<Vec<super::derive_basis::BasisMove>>)>,
    /// OVERHAUL-1103 O-20: the instruments with a ready candidate whose common-truth view could
    /// not be read for their preview facts ([`Runner::fill_list_view_facts`]), with why — what
    /// the planning pass names such a candidate's missing preview by
    /// ([`super::candidate_lists::PREVIEW_VIEW_UNREADABLE`]). Tried again at every refresh.
    list_view_unread: BTreeMap<String, String>,
    /// The standing capital rank's inputs (정민님 2026-10-21, `runner/rank.rs`): each ready
    /// candidate's preview card kept whole, its sector, RS and ADV, and its planner facts —
    /// computed with its preview, on the same key. Not carried: refilled as the previews are.
    rank_basis: BTreeMap<String, rank::RankBasis>,
    /// Each account's standing order and its holds' sizing, kept while their inputs stand
    /// (`runner/rank.rs`).
    rank_cache: std::sync::Mutex<rank::RankCache>,
    execution_cursor: u64,
    /// Whether the stuck lots' latest reconciliation answers were read again this run
    /// ([`Runner::restate_stuck`]).
    stuck_restated: bool,
    /// OVERHAUL-1103 O-24b: whether the refusals of the refused leg orders the lots did not keep
    /// were read from the execution ledger this run (`ManageRuntime::refused_legs_unread`).
    leg_refusals_read: bool,
    /// The latest Family per instrument, mirrored from what the scan took.
    families: BTreeMap<String, FamilyFact>,
    /// Instrument → market, from the views.
    markets: BTreeMap<String, MarketId>,
    /// The §2 universe floors computed since the last report
    /// ([`TickReport::liquidity_floors`]).
    floors_set: Vec<KrFloorReading>,
    /// The past sessions' regular totals (`regular_sessions.rs`).
    regular: RegularSessionBook,
    /// The KR X-1 floor reading of each session, by session date.
    kr_x1: BTreeMap<NaiveDate, KrX1Reading>,
    /// The X-1 floors each market's newest session was set with, for the
    /// display pass only (`runner_facts.rs`, [`Runner::runner_facts`]).
    held_floors: super::runner_facts::HeldFloors,
    /// KR X-1 readings computed since the last report
    /// ([`TickReport::x1_floors`]).
    x1_set: Vec<KrX1Reading>,
    /// Session inputs set since the last report
    /// ([`TickReport::session_inputs`]).
    inputs_set: Vec<SessionInputsRecord>,
    /// What the book read at the probes since the last report
    /// ([`TickReport::regular_sessions`]).
    regular_read: Vec<(MarketId, RegularReadReport)>,
    /// Instrument → its latest execution-critical market event.
    market_events: BTreeMap<String, i64>,
    /// `rs_3m_vs_sector_pp`'s member returns (`Runner::rs_inputs`), keyed by
    /// member, window start and end, and the price basis' generation. A cache.
    rs_member_returns: std::sync::Mutex<RsMemberReturns>,
    /// Each market's universe by sector — its members with a market cap, in universe order — at
    /// one instant ([`Runner::sector_peer_map`], RUNNER-LOOP-1020 C2): every candidate's RS read
    /// walked the whole universe for its sector's peers.
    sector_peers_memo: std::sync::Mutex<BTreeMap<&'static str, (i64, SectorPeerMap)>>,
    /// Where a name's missing minute lane is explained (SB-47 part 2,
    /// `lane_cause.rs`); `None` = not set (tests, replays without a collector).
    lane_causes: Option<super::lane_cause::LaneCauseSources>,
    /// The deployment's universe and the refresh beside it ([`Runner::set_universe_refresh`]).
    universe_refresh: Option<UniverseRefresh>,
    /// The latest `HEALTHY` `FEATURE.atr_14` of each instrument a view showed
    /// (`discovery::view_hints`): the HOT demand's band yardstick
    /// ([`Runner::demand_hints`]). A cache: not carried, refilled by the
    /// boot's replay and every later view.
    view_atr: BTreeMap<String, f64>,
    /// The latest judged `STRUCTURE.SETUPS` lines of each instrument a view
    /// showed, by pair: the line an `OBSERVING` setup candidate will freeze,
    /// which the HOT demand measures its distance to. A cache, as `view_atr`.
    setup_lines: BTreeMap<String, BTreeMap<(&'static str, Timing), Price>>,
    /// The nearest WATCH pair (`|E − close| / ATR`) of each instrument's latest judged
    /// `STRUCTURE.SETUPS` day that names one (`discovery::view_watch`): the `SETUP_WATCH` demand's
    /// `D1_WATCH` source ([`Runner::watch_claims`]). A cache, as `setup_lines`.
    setup_watch: BTreeMap<String, f64>,
    /// FLOW-1018 §1-7 '프로필' (G2 strategy audit M1): the instruments of the rebuy watches in
    /// force at the latest [`Runner::judge_watch`] (`ManageRuntime::rebuy_watched`), with the
    /// lot's market — the `SETUP_WATCH` demand's `REBUY_WATCH` source.
    rebuy_watch: BTreeMap<String, MarketId>,
    /// FLOW-1018 §1-1 (G2 strategy audit M11): the junk filter's day census per market — by
    /// (market code, session), each judged instrument's latest class
    /// (`junk_filter::census_class`); the two newest sessions of a market kept.
    junk_census: JunkCensus,
    /// §9-3 X3: what the views since the last tick stated of each instrument's playbook zone
    /// ([`super::human::playbook_band`]; `None` withdraws one), handed to the host before a
    /// person's orders are placed ([`HostService::state_playbook_bands`]). A view whose
    /// `STRUCTURE.CONFLUENCE` fact is below `HEALTHY` or states no band withdraws the zone; a
    /// view without the fact keeps the last statement. Not carried: the boot's replay and
    /// every later view state them again.
    band_statements: BTreeMap<String, Option<super::human::PlaybookBand>>,
    /// §9-3 (audit #4 HIGH-1, 10-15): the instruments of a person's `NEW_ENTRY` and `ADD`
    /// handoffs the latest tick left unplaced, by their account's market — the HOT demand's
    /// `PENDING_ENTRY` claims ([`Runner::human_claims`]), so execd reconciles the broker truth
    /// their placing waits on ([`human_brake`]). Not carried: every tick reads the handoffs again.
    human_claims: BTreeMap<String, MarketId>,
    /// Lead 46 2026-10-13: candidate id → a trigger the Shadow account's
    /// planner refused only because the instrument's broker truth was not
    /// fresh (`TRUTH_LAPSED` / `TRUTH_MISSING` / `TRUTH_RECOVERING`), held
    /// `TRIGGERED` and judged again each tick until the truth is fresh or
    /// [`TRUTH_HOLD_NS`] passed ([`Runner::hold_for_truth`]). Not restored: a
    /// restart releases every unplanned trigger (`release_unplanned`).
    truth_holds: BTreeMap<String, TruthHold>,
    /// A paper account's triggers its planner refused for lapsed broker truth (`TRUTH_LAPSED`),
    /// `(account, candidate)` → the first refusal's decision instant: judged again at each tick
    /// the Shadow account still holds the trigger (`truth_holds`), until [`TRUTH_HOLD_NS`] —
    /// RUNNER-LOOP-1020 A4 (2026-10-20 every paper trigger was refused once and never again).
    /// Only a refusal is retried, so no order is ever sent twice. The view it was judged on is
    /// kept: a retry tick may bring none, and the Shadow account's hold (and its view) ends when
    /// that account plans the trigger. A planning-pass draft's retry is the pass's own
    /// (`Runner::mark_pass_judged`).
    paper_truth_lapsed: BTreeMap<(String, String), (i64, Option<TruthView>)>,
    /// The planning pass's settings (FIX-1021 A3, `runner/resting.rs`;
    /// [`Runner::set_resting_policy`]).
    resting_policy: RestingPolicy,
    /// The lots whose missing entry ATR this process tried to freeze (`runner/entry_atr.rs`):
    /// once a process each — a restart tries again.
    entry_atr_tried: BTreeSet<String>,
    /// What each account's planner judged of the pass's candidates, by session and scenario
    /// revision (`runner/resting.rs`, "When"). Not restored: a restart judges each once more —
    /// the ledger holds one order per instrument whatever is judged again.
    pass_seen: resting::PassSeen,
    /// 2026-10-28 (lead decision): the planning pass's drafts refused for cash, with the free cash
    /// they were refused on (`runner/resting.rs` [`resting::CashWaits`]).
    cash_waits: resting::CashWaits,
    /// The pass's drafts of this tick, by entry decision (`PositionPin::entry_decision_id`), with
    /// the accounts that plan each (FIX-1021 A8: one account's draft is no other's).
    pass_accounts: BTreeMap<String, BTreeSet<String>>,
    /// OVERHAUL-1103 D10: the pre-open read's seats named before the open and its last verdicts
    /// (`runner/resting/pre_open.rs`).
    pre_open: resting::PreOpenState,
    /// How often a tick pumps the execution transport ([`MID_TICK_PUMP_EVERY`];
    /// [`Runner::set_mid_tick_pump_every`]).
    mid_tick_every: std::time::Duration,
    /// The §7-1c freeze verdict of each open lot, per admissible snapshot and date
    /// (`disclosure.rs`).
    disclosure_exits: disclosure::ExitMemo,
    /// Market code → the capabilities whose age is the market event.
    critical: BTreeMap<&'static str, BTreeSet<CapabilityId>>,
    closes: BTreeMap<String, i64>,
    backlog: VecDeque<NormalizedFact>,
    /// Decision inputs a refused tick applied, to apply again.
    pending: Option<InjectedWire>,
    /// (account, instrument) -> why adds hold while a capital action of the held lot is
    /// unresolved (`plan/LIVE.md` LIVE-12), as this tick's step ④½ left it.
    corporate_blocks: BTreeMap<(String, String), String>,
    /// What step ④¾ could not restate — by position, or `<account>:fees` · `:cash` ·
    /// `:ledger:<n>` — with its account and code: each is stated when new or changed
    /// (FIX-1025 A10), not on every tick it lasts.
    restate_refusals: BTreeMap<String, (String, &'static str, String)>,
    /// Step ④¾'s first answers stating fewer shares than a lot's book, held until a second
    /// answer confirms them (LIVE-3b, [`confirm`]).
    holding_confirm: confirm::HoldingConfirm,
    /// 정민님 2026-11-03: each system lot whose shares step ④¾'s guarded broker answers state
    /// otherwise, by position id — the last answer counted, how many distinct ones in a row, and
    /// whether `LOT_BROKER_QTY_DIVERGED` went out this episode ([`Runner::diverged_lots`]).
    qty_diverged: BTreeMap<String, Diverged>,
    /// The lots' notes and the accounts' session rows (FIX-1025 B4/B10, `lot_notes.rs`).
    notes: super::lot_notes::NoteBook,
    exits_first: bool,
    /// The boot's views are still to be decided on (module doc, "Boot" step
    /// 6): cleared by the first tick that decided and did not have its commit
    /// refused.
    boot_views_due: bool,
    /// Instruments owed a scenario view (module doc, "Scenario follow-up"):
    /// those whose candidates turned `OBSERVING` at the last tick that
    /// decided. Not carried: the boot owes one to every `OBSERVING`
    /// candidate's instrument.
    followups: BTreeSet<String>,
    /// The daily feeds this boot took from their first fact, by source name,
    /// with their routes (module doc, "Boot" step 2: a restated history).
    restated_daily: BTreeMap<String, String>,
    /// The boot's instant (unix).
    boot_ns: i64,
    /// The daily sources that may still hold facts due at the boot:
    /// no tick decides until none does (module doc, "Boot" step 6).
    catch_up: BTreeSet<String>,
    /// Instruments whose views reached no decision while a daily source
    /// caught up: the first tick that decides takes their views at its
    /// instant (module doc, "Boot" step 6).
    withheld: BTreeSet<String>,
    /// A commit failed and the scan and management have not been restored
    /// from the file since: the next tick restores them before anything else.
    resync_due: bool,
    /// The newest `S1` print per instrument, for the display valuation only
    /// (`valuation.rs`); no decision reads it.
    marks: MarkBook,
    /// The deployment's instrument → market list (`shadow_config.v1`
    /// `instruments[]`), for the display valuation and a person's entry only
    /// (§9-3: the person names the instrument, which no view may have shown
    /// since the boot — `Runner::place_entry`): `markets` is what the views
    /// said and stays every system decision's one attribution.
    declared_markets: BTreeMap<String, MarketId>,
    /// The daily screens, RS and sector cross-sections behind the §3-3 grade
    /// of an S04 candidate (`derive_grade.rs`), with the reference rows they
    /// read (`derive_reference.rs`, refreshed at every daily probe): the
    /// starter reads it, the display valuation restates it. A cache of the bar
    /// store and the rows at the instant asked. It also holds the official
    /// traded values observed beside the bars that carry none
    /// (`daily_values.rs`, refreshed at every daily probe): the KR traded
    /// value it reads, and the US and KR universe gates' and the §6 ADV's.
    grades: GradeBook,
    /// The DAT-24 lake inputs (`runner_inputs.rs`): the KR designation the
    /// A16 and universe gates read, refreshed at every daily probe.
    lake_inputs: LakeInputs,
    /// The disclosure seeds' filing ids already logged (`Runner::catalyst_seeds`).
    seeds_logged: BTreeSet<String>,
    /// The KR investor flows window (`kr_flow.rs`, SB-64): the flow record rows' source,
    /// refreshed at every daily probe.
    kr_flow: super::kr_flow::KrFlowBook,
    /// The held instruments' extended-session tape (`extended_tape.rs`, SB-67),
    /// refreshed on every tick (a bucket read again when its `CURRENT` moved).
    extended: super::extended_tape::ExtendedTapeBook,
    /// What the collector's REST minute tape received of the held instruments
    /// (`rest_coverage.rs`, lead 6e V7): the feature layer's M1 receipt, refreshed
    /// at every gates read.
    rest_coverage: super::rest_coverage::RestCoverageBook,
    /// The US regime bases' table and daily bars (`regime_basis.rs`): what a
    /// US instrument's §5-3 `regime_mult` and `vol_mult` read, refreshed at
    /// every daily probe.
    regime_basis: RegimeBasisBook,
    /// The setup packages' pinned capital priority table
    /// (`setup_priority.rs`, `Derivations::setup_priority`): the planner's
    /// capital order (`plan.rs`, "Capital priority").
    setup_priority: Option<SetupPriorityTable>,
    /// The §2 universe gate's floors (`universe_gate.rs`), a cache.
    universe_gate: UniverseGate,
    /// The §2 verdict of each instrument the HOT watch list would claim ([`Runner::judge_watch`],
    /// lead 08 2026-10-14): judged once per completed session, kept while it is claimable.
    watch_gate: BTreeMap<String, WatchGate>,
    /// The KRX ranking lists' newest snapshot reported (`ranks.rs`): a tick
    /// reports the book ([`TickReport::ranks`]) when it moved.
    rank_snapshot_ns: BTreeMap<&'static str, Option<i64>>,
    /// Per open candidate, the end of the newest `M1` its last `JUDGE_LAG` row was late on
    /// (`latency.rs`: one row per such bar).
    judge_lag_seen: BTreeMap<String, Option<i64>>,
    /// The discovery faults reported this session: `(scope, code)`, and the
    /// local date of the KR session they belong to (a new date clears them).
    discovery_faults_seen: (Option<NaiveDate>, BTreeSet<(String, &'static str)>),
    /// The tick's KR ranking lists, restricted to the KR universe: what the
    /// score supply's ranking readings read (`Runner::score_market_sources`).
    rank_book: super::ranks::RankBook,
    /// The US has no lists: its book is always `NotApplicable`.
    us_rank_book: super::ranks::RankBook,
    /// The KR industry indexes the last tick read (`sector_index.rs`, SB-64): the intraday
    /// sector readings' source.
    sector_index_book: super::sector_index::SectorIndexBook,
    /// The US index ETFs the last tick read (`sector_index.rs`, lead 46 2026-10-13).
    us_sector_index_book: super::sector_index::SectorIndexBook,
    /// [`Runner::sector_members`] of one market at one instant, read again by every account and
    /// every caller of that instant: the walk covers the whole universe (2026-10-20 it ran per
    /// account per tick inside `tick.plan.entries`).
    sector_members_memo: std::sync::Mutex<
        Option<(
            MarketId,
            i64,
            Vec<stock_features::score_inputs::SectorMember>,
        )>,
    >,
    /// The intraday lanes' lake seeds (`lake_intraday.rs`): one per daily
    /// feed — its market and instruments, the lake root's minute history.
    /// Empty without a lake root.
    intraday_seeds: Vec<IntradayHistory>,
    /// The market-local date each market's lanes were last seeded on
    /// ([`Runner::seed_intraday_due`]), by market code.
    intraday_seeded: BTreeMap<String, NaiveDate>,
    /// A seed queued facts in common truth that the next tick must drain
    /// even when it applies no input ([`Runner::seed_intraday_due`]).
    intraday_drain_due: bool,
    /// The gate preview ([`Runner::set_gate_preview`]); `None` = off.
    gate_preview: Option<GatePreviewState>,
    /// When each account's plan reservation was last stated and on what cash
    /// ([`Runner::plan_funding_stated`]), by account id.
    funding_stated: BTreeMap<String, FundingStated>,
    /// The daily loss limit, ppm of the account's last close ([`Runner::set_daily_loss_limit`]);
    /// 0 = off.
    daily_loss_ppm: i64,
    /// Each account's breach of the daily loss limit this session: its date, instant and the
    /// loss it breached at, basis points of the last close ([`Runner::daily_loss_hold`]).
    loss_since: std::sync::Mutex<BTreeMap<String, (NaiveDate, i64, i128)>>,
    /// The day's records as the file holds them and what the next commit states (FIX-1025 B6,
    /// `day_book.rs`).
    day_book: super::day_book::DayBook,
    /// Every card graded, A to D, with its breakdown — the analysis lake's `card_day` file
    /// (정민님 2026-11-03, `card_tape.rs`); written off the tick, never in its commit.
    card_tape: super::card_tape::CardTape,
}

// ── helpers ──────────────────────────────────────────────────────────────────

/// The planner's A16 reading of a `kr_status` reading (`plan.rs`
/// [`DesignationGate`]).
fn designation_of(reading: DesignationReading) -> DesignationGate {
    use stock_data::kr_status::Designation;
    match reading {
        DesignationReading::Decided {
            designation,
            observed_ns,
        } => match designation {
            Designation::Clear { .. } => DesignationGate::Clear { observed_ns },
            Designation::Blocked { blocks, .. } => DesignationGate::Blocked {
                blocks: blocks.iter().map(|block| block.code()).collect(),
                observed_ns,
            },
            Designation::Unknown {
                missing,
                unknown_codes,
            } => DesignationGate::Unknown {
                reason: format!(
                    "the kr_status observation at {observed_ns} cannot decide: missing \
                     {missing:?}, outside the table {unknown_codes:?}"
                ),
                observed: true,
            },
        },
        DesignationReading::Unknown(reason) => DesignationGate::Unknown {
            reason,
            observed: false,
        },
    }
}

/// The volume of `instrument`'s consolidated `D1` bar of `day` — the KIS US
/// daily's — knowable at `cutoff_ns`; `None` without one, or a non-positive
/// one (`regular_sessions.rs`, the US share's denominator).
fn consolidated_volume(
    bars: &BarStore,
    market: MarketId,
    instrument: &str,
    day: NaiveDate,
    cutoff_ns: i64,
) -> Option<f64> {
    bars.completed(instrument, Timeframe::D1)
        .filter(|completed| completed.provenance.available_at_ns <= cutoff_ns)
        .find(|completed| {
            local_datetime(completed.bar.ts_ns(), market_tz(market)).date_naive() == day
        })
        .map(|completed| completed.bar.volume())
        .filter(|volume| *volume > 0)
        .map(|volume| volume as f64)
}

/// The deployment's universe of `market`: every instrument its daily feeds
/// read — known from boot, before any view of them — and every one a view
/// attributed to it, benchmarks left out, each once.
fn universe_of<'a>(
    sources: &'a BTreeMap<String, Slot>,
    markets: &'a BTreeMap<String, MarketId>,
    derivation: Option<&Derivation>,
    market: MarketId,
) -> Vec<&'a str> {
    sources
        .values()
        .filter_map(|slot| slot.daily.as_ref())
        .filter(|daily| daily.feed.market == market)
        .flat_map(|daily| daily.feed.instruments.iter().map(String::as_str))
        .chain(
            markets
                .iter()
                .filter(|(_, of)| **of == market)
                .map(|(id, _)| id.as_str()),
        )
        .filter(|id| !derivation.is_some_and(|derivation| derivation.is_benchmark(id)))
        .collect::<BTreeSet<&str>>()
        .into_iter()
        .collect()
}

/// The market-local date of `at_ns`.
fn local_date_of(market: MarketId, at_ns: i64) -> NaiveDate {
    stock_data::calendar::local_datetime(at_ns, stock_data::calendar::market_tz(market))
        .date_naive()
}

/// The last `count` sessions of `market` completed by `now_ns`, ascending (`kr_flow.rs`): open days
/// of `calendar` whose regular session ended at or before the instant, walking back from its
/// local date; fewer when the calendar cannot place one.
fn completed_sessions(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    now_ns: i64,
    count: usize,
) -> Vec<NaiveDate> {
    let mut day = local_date_of(market, now_ns);
    let ended = |day: NaiveDate| {
        stock_data::resample::session_interval(Timeframe::D1, calendar, day)
            .ok()
            .flatten()
            .is_some_and(|session| session.end_ns <= now_ns)
    };
    let mut out = Vec::with_capacity(count);
    if !ended(day) {
        match super::derive_acc::walk(calendar, day, false) {
            Some(before) => day = before,
            None => return out,
        }
    } else if calendar.is_open_day(day) != Some(true) {
        return out;
    }
    while out.len() < count {
        out.push(day);
        match super::derive_acc::walk(calendar, day, false) {
            Some(before) => day = before,
            None => break,
        }
    }
    out.reverse();
    out
}

/// Common truth's time: the wall instant on both axes (module doc, "No
/// journal").
const fn truth_time(now: Time) -> Time {
    Time {
        monotonic_ns: now.unix_ns,
        unix_ns: now.unix_ns,
    }
}

/// The instant every source input is due by, for reading a source to its end.
const FAR: Time = Time {
    monotonic_ns: i64::MAX,
    unix_ns: i64::MAX,
};

fn decision_pit(at_ns: i64) -> Result<Pit4> {
    Ok(Pit4::new(at_ns, at_ns, at_ns, at_ns)?)
}

fn composition(error: impl core::fmt::Display) -> HostError {
    HostError::Composition(error.to_string())
}

/// An engine duration, `None` when the monotonic clock went back — no
/// sample, rather than a sample of zero.
fn elapsed(from: i64, to: i64) -> Option<u64> {
    u64::try_from(to.checked_sub(from)?).ok()
}

/// Closes one OPS-15 tick stage ([`TickReport::stage_ns`]) at a fresh engine
/// instant and opens the next at it.
/// A market's universe by sector ([`Runner::sector_peer_map`]).
type SectorPeerMap = std::sync::Arc<BTreeMap<String, Vec<(String, f64)>>>;

/// How often a runner tick pumps the execution transport ([`Runner::tick_with_pump`]).
pub const MID_TICK_PUMP_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// The execution transport's pump a runner tick calls ([`Runner::tick_with_pump`]): it takes the
/// host and the tick's clock, samples the clock for each frame it hands the host, and returns
/// the last instant it used (`None` = it handed the host nothing). It never applies an
/// `ExecutionUpdate` — the tick has read the execution events already; those wait for the
/// loop's own transport visit.
pub type Pump<'a> = dyn FnMut(&mut HostService, &mut dyn Clock) -> Result<Option<Time>> + 'a;

/// One stretch of a tick that pumps: the host and clock lent to [`Pump`], at most once per
/// [`MID_TICK_PUMP_EVERY`], and the latest instant the host was handed.
struct MidTick<'p, 'a, 'h, 'c> {
    pump: &'p mut Pump<'a>,
    host: &'h mut HostService,
    clock: &'c mut dyn Clock,
    host_now: Time,
    every: std::time::Duration,
    last: std::time::Instant,
}

impl<'p, 'a, 'h, 'c> MidTick<'p, 'a, 'h, 'c> {
    fn new(
        pump: &'p mut Pump<'a>,
        host: &'h mut HostService,
        clock: &'c mut dyn Clock,
        host_now: Time,
        every: std::time::Duration,
    ) -> Self {
        Self {
            pump,
            host,
            clock,
            host_now,
            every,
            last: std::time::Instant::now(),
        }
    }

    fn pump(&mut self) -> Result<()> {
        if self.last.elapsed() < self.every {
            return Ok(());
        }
        self.last = std::time::Instant::now();
        if let Some(at) = (self.pump)(self.host, self.clock)?
            && at.monotonic_ns > self.host_now.monotonic_ns
        {
            self.host_now = at;
        }
        Ok(())
    }
}

/// A planner refusal for broker truth that was on record and has lapsed (`plan::truth_condition`
/// `TRUTH_LAPSED`) — the one refusal a paper account judges again (RUNNER-LOOP-1020 A4).
fn truth_lapsed(row: &stock_runtime::no_trade::NoTradeRecord) -> bool {
    row.missing_condition()
        .is_some_and(|condition| condition.starts_with("TRUTH_LAPSED"))
}

/// Where one tick's account reads ([`Runner::read_accounts`], one to three a tick) spent their
/// wall time — `wall.tick.accounts.*` (DESK-1101 P3-1: `tick.accounts` was the largest stage of
/// an idle tick, 11-02, and its SQL alone reads in a few ms).
#[derive(Debug, Default)]
struct AccountsSpent {
    /// The reads of the tick.
    reads: u64,
    /// In `HostService::capital_view`.
    capital_view_ns: u128,
    /// In `HostService::open_lots`.
    open_lots_ns: u128,
    /// The whole of each read.
    total_ns: u128,
}

impl AccountsSpent {
    /// The tick's `wall.tick.accounts.*` stages.
    fn stages(&self) -> [(&'static str, u64); 4] {
        let ns = |ns: u128| u64::try_from(ns).unwrap_or(u64::MAX);
        [
            ("wall.tick.accounts.capital_view", ns(self.capital_view_ns)),
            ("wall.tick.accounts.open_lots", ns(self.open_lots_ns)),
            ("wall.tick.accounts.reads_total", ns(self.total_ns)),
            (
                "wall.tick.accounts.reads_x1e6",
                self.reads.saturating_mul(1_000_000),
            ),
        ]
    }
}

/// [`stage_mark`] on the wall clock (`Runner::tick`'s `wall` stages).
fn wall_mark(from: &mut std::time::Instant, report: &mut TickReport, stage: &'static str) {
    report.stage_ns.push((
        stage,
        u64::try_from(from.elapsed().as_nanos()).unwrap_or(u64::MAX),
    ));
    *from = std::time::Instant::now();
}

/// Closes `stage` at a fresh sample of `clock`, which it returns: the instant the stage ended
/// (the account reads judge their broker reads at it — OVERHAUL-1103 item 2).
fn stage_mark(
    clock: &mut impl Clock,
    from: &mut i64,
    report: &mut TickReport,
    stage: &'static str,
) -> Result<Time> {
    let sample = clock.sample()?;
    let now = sample.monotonic_ns;
    if let Some(ns) = elapsed(*from, now) {
        report.stage_ns.push((stage, ns));
    }
    *from = now;
    Ok(sample)
}

/// The instant a tick's account read judges the broker reads at (OVERHAUL-1103 item 2): the
/// later of the tick's instant and `ended` — a clock sample taken after every read the tick's
/// pumps delivered — so a read the tick received after its start has its true age, never a
/// negative one. A scripted clock that does not move leaves it at the tick's instant.
fn reads_instant(now: Time, ended: Time) -> Time {
    if ended.unix_ns > now.unix_ns {
        ended
    } else {
        now
    }
}

/// The revision a scenario factory note's words name (` revision=<n>`), as written; empty when
/// they name none.
fn revision_number(detail: &str) -> String {
    detail
        .split_once(" revision=")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .unwrap_or_default()
        .to_owned()
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

/// The session of `date` on `calendar`, `None` when the day is closed.
/// The session a balance answer read at `read_ns` may make the session row of
/// (`Runner::account_days`): the session of the read's own market date, or — US, a read on a
/// day with no session — the last session completed by then. KIS 모의 해외 settles a Friday in
/// Monday's KST batch (`lot_notes::us_settle_floor_ns`), read on New York's Sunday (정민님
/// 2026-11-04). `None` when the calendar cannot answer or no session applies.
fn day_row_session(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    read_ns: i64,
) -> Option<Session> {
    match session_on(calendar, local_date(market, read_ns)) {
        Ok(Some(session)) => Some(session),
        Ok(None) if market == MarketId::Us => {
            let last = calendar.latest_completed_session(read_ns).ok()??;
            session_on(calendar, last).ok().flatten()
        }
        _ => None,
    }
}

fn session_on(calendar: &dyn MarketCalendar, date: NaiveDate) -> Result<Option<Session>> {
    let Some(interval) = session_interval(Timeframe::D1, calendar, date).map_err(composition)?
    else {
        return Ok(None);
    };
    let mut over_ns = interval.end_ns;
    for _ in 0..=24 * 60 {
        match calendar.session_state(over_ns).map_err(composition)? {
            SessionState::OpenAuction | SessionState::Regular | SessionState::CloseAuction => {
                over_ns = over_ns
                    .checked_add(MINUTE_NS)
                    .ok_or_else(|| composition("session end overflows"))?;
            }
            _ => {
                return Ok(Some(Session {
                    date,
                    open_ns: interval.start_ns,
                    close_ns: interval.end_ns,
                    over_ns,
                }));
            }
        }
    }
    Err(composition(format!("the session of {date} never ends")))
}

/// OVERHAUL-1103 O-17: an open lot's earnings event ahead (`TickReport::lot_earnings`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LotEarnings {
    /// The lot.
    pub lot_id: String,
    /// Its instrument.
    pub instrument: String,
    /// `LOT_EARNINGS_AHEAD{date=…,hour=…}`.
    pub note: String,
    /// The event's day.
    pub date: NaiveDate,
    /// Its first reaction session after the tick's session.
    pub sessions: i64,
    /// The date's source.
    pub source: &'static str,
}

/// The session `at_ns` belongs to: today's until it is over, else the next
/// trading day's. The runs and the tails (`lake_tail.rs`) keep this one rule.
pub(super) fn session_of(calendar: &dyn MarketCalendar, at_ns: i64) -> Result<Session> {
    let today = local_date(calendar.market(), at_ns);
    for offset in 0..=SESSION_SEARCH_DAYS {
        let date = today
            .checked_add_days(Days::new(offset))
            .ok_or_else(|| composition("session date overflows"))?;
        if let Some(session) = session_on(calendar, date)?
            && at_ns < session.over_ns
        {
            return Ok(session);
        }
    }
    Err(composition(format!(
        "no {} trading day within {SESSION_SEARCH_DAYS} days of {today}",
        calendar.market()
    )))
}

/// The ingest instant sources are merged on, and an input is due at.
fn input_instant(input: &RuntimeInput, now: Time) -> i64 {
    match input {
        RuntimeInput::Fact { fact } => fact.ingested_at_ns,
        _ => now.unix_ns,
    }
}

/// Local midnight of `at_ns`'s date in `market`: where today's seeded tape
/// starts (module doc, "Boot"), and the first date a tail reads
/// (`lake_tail.rs`).
pub(super) fn day_start(market: MarketId, at_ns: i64) -> Result<i64> {
    local_date(market, at_ns)
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| midnight.and_local_timezone(market_tz(market)).earliest())
        .and_then(|midnight| midnight.timestamp_nanos_opt())
        .ok_or_else(|| composition(format!("no {market} midnight before {at_ns}")))
}

/// The daily partition of `month`'s first day, below the lake's `bars`
/// dataset: `market=<M>/tf=D1/period=YYYY-MM`.
fn daily_partition(market: MarketId, month: NaiveDate) -> Result<String> {
    let path = bars_partition(market, Timeframe::D1, &month.to_string()).map_err(composition)?;
    let prefix = format!("{LAKE_CANONICAL}/{BARS_DATASET}/");
    path.strip_prefix(&prefix)
        .map(str::to_owned)
        .ok_or_else(|| composition(format!("{path} is not below {prefix}")))
}

/// The first day of the month of `at_ns` in `market`, and of the month before.
fn months_of(market: MarketId, at_ns: i64) -> Result<[NaiveDate; 2]> {
    let first = local_date(market, at_ns)
        .with_day(1)
        .ok_or_else(|| composition("a month without a first day"))?;
    let before = first
        .checked_sub_months(Months::new(1))
        .ok_or_else(|| composition(format!("no month before {first}")))?;
    Ok([first, before])
}

/// The committed generation `CURRENT` names for a `bars` partition; `None`
/// when nothing was ever committed there.
fn current_generation(root: &Path, partition: &str) -> Result<Option<u64>> {
    let dir =
        stock_lake::layout::partition_dir(root, BARS_DATASET, partition).map_err(composition)?;
    stock_lake::layout::read_current(&dir).map_err(composition)
}

/// The last view of each instrument, by delivery sequence.
fn last_views(views: &[TruthView]) -> BTreeMap<&str, &TruthView> {
    let mut last: BTreeMap<&str, &TruthView> = BTreeMap::new();
    for view in views {
        let held = last.entry(view.instrument.as_str()).or_insert(view);
        if view.delivery_seq > held.delivery_seq {
            *held = view;
        }
    }
    last
}

/// Adds `why` to `instrument`'s add block: beside a block already there (`; `), so a
/// capital action's reason (LIVE-12) is never hidden by a disclosure's or a list's.
fn add_block(blocks: &mut BTreeMap<String, String>, instrument: &str, why: &str) {
    blocks
        .entry(instrument.to_owned())
        .and_modify(|held| {
            if !held.contains(why) {
                held.push_str("; ");
                held.push_str(why);
            }
        })
        .or_insert_with(|| why.to_owned());
}

/// The account's capital base, for the notional cap of an absorption add and a
/// holding revision's legs (a pyramid add is exempt, 정민님 2026-10-21): the
/// broker's own total (총평가금액, [`CapitalView::broker_equity`], FIX-1025 A9)
/// when execd stated one; else `AccountSnapshot::capital_base` of the view —
/// `cash_available + hard_reserved + Σ holdings`, each holding at its market
/// value where `marks` has one, else at cost (lead 46 2026-10-13), the
/// planner's composition (`PlanAccount::from_view_marked`). `None` when the
/// view cannot be stated as a snapshot.
fn capital_base(view: &CapitalView, marks: &BTreeMap<String, MarkedHolding>) -> Option<Money> {
    if let Some(total) = view
        .broker_equity
        .filter(|total| total.scale() == view.scale)
    {
        return Some(total);
    }
    let mut positions = Vec::with_capacity(view.deployed_by_instrument.len());
    for (instrument, cost) in &view.deployed_by_instrument {
        let notional = marks
            .get(instrument)
            .filter(|marked| marked.value.scale() == view.scale)
            .map_or(*cost, |marked| marked.value);
        positions.push(
            PositionExposure::new(
                InstrumentId::new(instrument.clone()).ok()?,
                SectorId::new(UNCLASSIFIED_SECTOR).ok()?,
                notional,
            )
            .ok()?,
        );
    }
    AccountSnapshot::new(
        AccountId::new(view.account_id.clone()).ok()?,
        view.account_revision,
        view.cash_available,
        view.hard_reserved,
        positions,
    )
    .ok()?
    .capital_base()
    .ok()
}

/// The account's value the daily loss limit judges ([`Runner::daily_loss_hold`]): the ledger's
/// free cash, hard reservations and the account row's cost of every open lot (`deployed`), plus
/// each held instrument's unrealized P&L as the runner's own lots state it — `marks`' value less
/// `runner_cost`, their cost basis. The ledger books a fill the moment execd reports it; the
/// runner's lots take it at the tick's execution step, after the tick read the accounts. A fill
/// in between counts at cost, never as a loss (2026-10-22 09:03:46: three partial fills read
/// as −11.73 % for one tick and latched KR-PAPER-1's new risk for the day). An instrument
/// without a mark or without a runner lot counts at cost. `None` on a scale that differs or
/// an overflow.
fn loss_base(
    ledger: &CapitalView,
    marks: &BTreeMap<String, MarkedHolding>,
    runner_cost: &BTreeMap<String, i128>,
) -> Option<i128> {
    let scale = ledger.scale;
    if ledger.cash_available.scale() != scale
        || ledger.hard_reserved.scale() != scale
        || ledger.deployed.scale() != scale
    {
        return None;
    }
    let mut base = i128::from(ledger.cash_available.raw())
        .checked_add(i128::from(ledger.hard_reserved.raw()))?
        .checked_add(i128::from(ledger.deployed.raw()))?;
    for (instrument, marked) in marks {
        if marked.value.scale() != scale {
            return None;
        }
        let Some(cost) = runner_cost.get(instrument) else {
            continue;
        };
        base = base.checked_add(i128::from(marked.value.raw()).checked_sub(*cost)?)?;
    }
    Some(base)
}

/// The planner's capital base of `view` as the desk shows it (lead 46
/// 2026-10-13): `{value, scale, basis, marked, at_cost, marks}` — the value
/// [`capital_base`] computes from `held` (the market values the planner reads,
/// `Runner::marked_holdings`), the holdings at a mark and those counted at cost
/// because never priced, and each mark's source, price and age. `value` is
/// null when the view cannot be stated as a snapshot.
fn capital_base_doc(
    view: &CapitalView,
    held: &BTreeMap<String, MarkedHolding>,
    now_ns: i64,
) -> serde_json::Value {
    let value = capital_base(view, held);
    let at_cost: Vec<&String> = view
        .deployed_by_instrument
        .keys()
        .filter(|instrument| !held.contains_key(*instrument))
        .collect();
    let marks: serde_json::Map<String, serde_json::Value> = held
        .iter()
        .filter(|(instrument, _)| view.deployed_by_instrument.contains_key(*instrument))
        .map(|(instrument, marked)| {
            (
                instrument.clone(),
                serde_json::json!({
                    "source": marked.source,
                    "mark": super::valuation::decimal(i128::from(marked.mark.raw()), marked.mark.scale()),
                    "value": super::valuation::decimal(i128::from(marked.value.raw()), marked.value.scale()),
                    "age_ns": now_ns.saturating_sub(marked.as_of_ns),
                }),
            )
        })
        .collect();
    serde_json::json!({
        "value": value.map(|value| super::valuation::decimal(i128::from(value.raw()), value.scale())),
        "basis": if view.broker_equity.is_some() {
            "BROKER_TOTAL_EVAL"
        } else {
            "CASH_RESERVED_HOLDINGS_AT_MARK"
        },
        "marked": marks.len(),
        "at_cost": at_cost,
        "marks": marks,
    })
}

/// What each instrument already commits: its open lots' cost plus its live
/// buys' reservations. `None` when the view's figures cannot be summed — the
/// capital base is then unknown too, and a capped add (the absorption add, a
/// holding revision's legs) holds.
fn exposure_by_instrument(view: &CapitalView) -> Option<BTreeMap<String, Money>> {
    let mut exposure: BTreeMap<String, Money> = view.deployed_by_instrument.clone();
    for (instrument, pending) in &view.pending_buy_by_instrument {
        let total = match exposure.get(instrument) {
            None => *pending,
            Some(held) if held.scale() == pending.scale() => {
                Money::new(held.raw().checked_add(pending.raw())?, held.scale()).ok()?
            }
            Some(_) => return None,
        };
        exposure.insert(instrument.clone(), total);
    }
    Some(exposure)
}

/// The regular sessions of `market` the feature layer's calendar reads (`Sources::set_sessions`),
/// ascending: back from the instant's local date at least to the session before it (the
/// disclosure verdicts' decision day) and to the session holding `oldest_ns` (the M1 lane's oldest
/// minute — the minute buckets are read inside the sessions only), then that date's when the
/// market trades it. A day the calendar does not know ends the walk: the layer answers what it
/// cannot place unknown. The scan states its candidates' the same way (`scan::entry`).
pub(super) fn feature_sessions(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    now_ns: i64,
    oldest_ns: Option<i64>,
) -> Vec<(i64, i64)> {
    let local = |at_ns: i64| local_datetime(at_ns, market_tz(market)).date_naive();
    let today = local(now_ns);
    let oldest = oldest_ns.map(local);
    let mut dates = Vec::new();
    let mut cursor = today;
    while let Some(previous) = super::derive_acc::walk(calendar, cursor, false) {
        dates.push(previous);
        cursor = previous;
        if oldest.is_none_or(|oldest| previous <= oldest) {
            break;
        }
    }
    dates.reverse();
    if calendar.is_open_day(today) == Some(true) {
        dates.push(today);
    }
    dates
        .into_iter()
        .filter_map(|date| {
            session_interval(Timeframe::D1, calendar, date)
                .ok()
                .flatten()
                .map(|session| (session.start_ns, session.end_ns))
        })
        .collect()
}

fn quote_state(quote: Option<PreflightQuote>, now_ns: i64, max_age_ns: i64) -> QuoteState {
    match quote {
        None => QuoteState::Absent,
        Some(quote)
            if quote.quality() == Quality::Healthy
                && quote.as_of_ns() <= now_ns
                && now_ns.saturating_sub(quote.as_of_ns()) <= max_age_ns =>
        {
            QuoteState::Usable
        }
        Some(_) => QuoteState::Unusable,
    }
}

fn execution_fact(record: &ExecutionEventRecord) -> ExecutionFact {
    ExecutionFact {
        causal_seq: record.causal_seq,
        event_id: record.event_id.clone(),
        intent_id: record.intent_id.clone(),
        account_id: record.account_id.clone(),
        instrument_id: record.instrument_id.clone(),
        side: record.side,
        event: record.event.clone(),
        occurred_at_ns: record.occurred_at_ns,
        order_id: record.order_id.clone(),
        state: record.state,
        cumulative_filled: record.cumulative_filled,
        remaining: record.remaining,
        cancelled: record.cancelled,
    }
}

/// The why_not marker of a trigger management neither ordered nor released
/// as its starter lot's main entry (the lot's books refused the decision).
const MAIN_REFUSED: &str = "MAIN_ENTRY_REFUSED";

/// `ATR(14)`'s capability (`derive.rs` `ATR_14`).
const ATR_FEATURE: &str = "FEATURE.atr_14";

/// The view with the BUY plans of `plans` that are its account's reserved:
/// what durable admission deducts before the next plan of the tick
/// (`notional + fee_budget` each, moved from free cash to hard reservations).
/// Another account's buys are its own cash's — the tick's accumulation is
/// per account.
fn spent(view: &CapitalView, plans: &[ExecutionPlan]) -> Result<CapitalView> {
    let mut amount: i64 = 0;
    for plan in plans {
        if plan.purpose != Purpose::Add {
            continue;
        }
        for intent in &plan.intents {
            if intent.side() != stock_position::Side::Buy
                || intent.account().account_id() != view.account_id
            {
                continue;
            }
            let notional = intent
                .qty()
                .raw()
                .checked_mul(plan.reservation_price.raw())
                .and_then(|notional| notional.checked_add(plan.fee_budget.raw()))
                .ok_or(HostError::Contract("a planned buy's reservation overflows"))?;
            amount = amount
                .checked_add(notional)
                .ok_or(HostError::Contract("a tick's buys overflow"))?;
        }
    }
    if amount == 0 {
        return Ok(view.clone());
    }
    let mut view = view.clone();
    view.cash_available = Money::new(view.cash_available.raw() - amount, view.scale)?;
    view.hard_reserved = Money::new(
        view.hard_reserved
            .raw()
            .checked_add(amount)
            .ok_or(HostError::Contract("the hard reservations overflow"))?,
        view.scale,
    )?;
    Ok(view)
}

/// `account` as one of the runner's accounts beside `held` ([`Runner::boot_with_paper`],
/// [`Runner::admit_paper`]): refused when no Shadow account of `held` trades its
/// market, its label is taken, or its fee schedule is another market's.
fn paper_account(
    held: &[Account],
    account: RunnerPaperAccount,
    quote_max_age_ns: i64,
) -> Result<Account> {
    if held
        .iter()
        .any(|taken| taken.key.account_id() == account.key.account_id())
    {
        return Err(HostError::Contract("an account label is taken twice"));
    }
    if account.fees.market() != account.key.market() {
        return Err(HostError::Contract(
            "an account's fee schedule is another market's",
        ));
    }
    Ok(Account {
        policy: PlanPolicy::v1(account.fees, quote_max_age_ns).map_err(composition)?,
        key: account.key,
        mode: ExecutionMode::Paper,
        tradable: Some(account.tradable),
        live_caps: None,
        // KIS 모의투자 — the one paper venue there is.
        venue: Some(stock_execution::BrokerVenue::KisPaper),
    })
}

/// `account` as one of the runner's live accounts beside `held`
/// ([`Runner::admit_live`]): refused when no Shadow account of `held` trades
/// its market, its label is taken, or its fee schedule is another market's —
/// a paper account's rules ([`paper_account`]), in `LIMITED_LIVE`, with no
/// tradable list.
fn live_account(
    held: &[Account],
    account: RunnerLiveAccount,
    quote_max_age_ns: i64,
) -> Result<Account> {
    if held
        .iter()
        .any(|taken| taken.key.account_id() == account.key.account_id())
    {
        return Err(HostError::Contract("an account label is taken twice"));
    }
    if account.fees.market() != account.key.market() {
        return Err(HostError::Contract(
            "an account's fee schedule is another market's",
        ));
    }
    Ok(Account {
        policy: PlanPolicy::v1(account.fees, quote_max_age_ns).map_err(composition)?,
        key: account.key,
        mode: ExecutionMode::LimitedLive,
        tradable: None,
        live_caps: Some((account.order_notional_cap, account.daily_new_risk_cap)),
        venue: Some(account.venue),
    })
}

/// A broker account's new-risk readiness this tick — a paper account's or a
/// live one's — and its sizing cash
/// (module doc, "Paper accounts"): the view's free cash becomes the broker's
/// orderable cash of the newest observation execd sent
/// (`HostService::broker_cash`; a live account's over the live link) less the
/// account's live BUY reservations created after that answer — the buys it
/// cannot count yet (FIX-1025 A9: the ledger's cash is not the cash truth).
/// KIS paper's orderable already nets a resting buy: US 2026-10-23 23:47:33
/// KST, CAI 305 @ 30.56 sent, 주문가능외화 55,237.42 → 45,823.41 at the next
/// answer (−9,414.01, the notional + 1.0 %) and never back while it rested; KR
/// 10-23 09:13:04, 121600 320 @ 57,300 sent, 62,811,915 → 44,794,103
/// (`C:\stock\logs` `PAPER_VENUE_STATUS`). No tradable list, no observation, broker reads not fresh at `now_ns`
/// (`BROKER_READ_STALE`, FIX-1025 D2),
/// one not usable at `now_ns` (`STALE`, `MISSING`, past its validity), or one
/// of another market or money scale: `Err(why)`, the account's new risk
/// `NOT_READY` and its view left as the ledger states it — never cash 0, and
/// never the ledger alone as if the broker had agreed. No exit reads it.
fn paper_cash(
    account: &Account,
    view: &mut CapitalView,
    host: &HostService,
    now_ns: i64,
) -> std::result::Result<(), String> {
    if let Some(Err(reason)) = &account.tradable {
        return Err(format!("PAPER_UNIVERSE_NOT_READY: {reason}"));
    }
    let Some(cash) = host.broker_cash(account.key.account_id()) else {
        return Err("BROKER_CASH_ABSENT: execd has sent no broker cash for the account".to_owned());
    };
    if cash.market != account.key.market() {
        return Err(format!(
            "BROKER_CASH_MARKET: the broker cash is {}'s, the account trades {}",
            cash.market.code(),
            account.key.market().code()
        ));
    }
    // FIX-1025 D2: the account's new risk goes only while its broker reads — balance and open
    // orders — are fresh (`BROKER_READ_STALE`); a venue that states none (`reads` absent) is
    // judged by its cash alone.
    if let Some(why) = cash.reads.and_then(|reads| reads.refusal_at(now_ns)) {
        return Err(why);
    }
    if !cash.usable_at(now_ns) {
        let why = cash.reason.as_deref().unwrap_or("not usable");
        return Err(if cash.quality == Quality::Healthy {
            format!(
                "BROKER_CASH_EXPIRED: observed at {}, valid until {}, now {now_ns}",
                cash.observed_at_ns, cash.valid_until_ns
            )
        } else {
            format!("BROKER_CASH_{}: {why}", cash.quality.code())
        });
    }
    view.cash_available = broker_free_cash(host, &account.key, cash, view.scale)?;
    Ok(())
}

/// The broker's free cash of `account` (FIX-1025 A9/A10): the orderable cash `cash` states less
/// the account's live BUY reservations created after that answer — the buys it cannot count yet
/// — never below zero, at `scale`. The view's cash ([`paper_cash`]) and the ledger's cash
/// restatement (step ④¾) are this one figure. `Err(why)` for no orderable figure or a read of
/// the reservations that fails.
fn broker_free_cash(
    host: &HostService,
    account: &AccountKey,
    cash: &crate::execution::BrokerCashObservation,
    scale: u8,
) -> std::result::Result<Money, String> {
    let Some(orderable) = cash.orderable_cash else {
        return Err("BROKER_CASH_MISSING: no orderable cash stated".to_owned());
    };
    if orderable.scale() != scale {
        return Err(format!(
            "BROKER_CASH_SCALE: the broker states scale {}, the ledger {scale}",
            orderable.scale()
        ));
    }
    let as_of = cash.as_of_ns.unwrap_or(cash.observed_at_ns);
    let unseen = host.buys_reserved_after(account, as_of).map_err(|error| {
        format!("BROKER_CASH_UNREAD: the account's buys since the answer: {error}")
    })?;
    Money::new(orderable.raw().saturating_sub(unseen).max(0), scale)
        .map_err(|error| format!("BROKER_CASH_SCALE: {error}"))
}

/// The first instant (wall ns) of `market`'s civil day at `at_ns` — the span a broker's day
/// figures (금일제비용) cover. `None` for a midnight the zone skips.
fn local_midnight_ns(market: MarketId, at_ns: i64) -> Option<i64> {
    use chrono::TimeZone as _;
    let tz = stock_data::calendar::market_tz(market);
    let day = local_date(market, at_ns);
    tz.from_local_datetime(&day.and_hms_opt(0, 0, 0)?)
        .earliest()?
        .timestamp_nanos_opt()
}

/// The plan reservation (owner 2026-10-22 "진입할 때 추가매수 물량까지 계산"): the open lots'
/// planned main entries and ladder legs not yet sent ([`ManageRuntime::plan_funding`] over
/// `view`'s free cash — a broker account's after [`paper_cash`]), moved from the free cash to the
/// hard reservations as durable admission moves a sent buy's (`spent`): the capital base is
/// unchanged, the planner's new entries and every add judge the cash the plans leave, and a
/// funded lot's own rung is placed against its claim (`ManageRuntime::set_plan_funding`).
/// Never negative: only the claims the cash holds are funded. Per account — a KR account's
/// lots never touch a US account's cash. No exit reads it.
fn plan_reserve(manage: &ManageRuntime, view: &mut CapitalView) -> Result<PlanFunding> {
    let funding = manage.plan_funding(&view.account_id, view.cash_available.raw());
    if funding.reserved > 0 {
        view.cash_available = Money::new(
            view.cash_available
                .raw()
                .checked_sub(funding.reserved)
                .ok_or(HostError::Contract("the plan reservation overflows"))?,
            view.scale,
        )?;
        view.hard_reserved = Money::new(
            view.hard_reserved
                .raw()
                .checked_add(funding.reserved)
                .ok_or(HostError::Contract("the hard reservations overflow"))?,
            view.scale,
        )?;
    }
    Ok(funding)
}

/// The `plan_reserve` document of an account's valuation row (owner 2026-10-22), for the desk —
/// and the paper status file (`shadow_config::RunnerPaper`, owner 2026-10-28): the cash judged,
/// what the funded plans hold, what the unfunded ones would need, the free cash new entries may
/// use, and each lot's line.
pub(crate) fn plan_reserve_figures(funding: &PlanFunding, scale: u8) -> serde_json::Value {
    let amount = |raw: i64| super::valuation::decimal(i128::from(raw), scale);
    serde_json::json!({
        "cash": amount(funding.cash),
        "reserved": amount(funding.reserved),
        "unfunded": amount(funding.unfunded),
        "available_for_new_entries": amount(funding.available()),
        "lots": funding.lots.iter().map(|lot| serde_json::json!({
            "position_id": lot.position_id,
            "claim": amount(lot.claim),
            "funded": lot.funded,
            "why": lot.why,
        })).collect::<Vec<_>>(),
    })
}

/// What step ⑦ plans from ([`Runner::plan_entries`]).
struct Entries<'a> {
    /// The scan's triggers of the tick.
    drafts: &'a [EntryIntentDraft],
    /// `(account, candidate)` whose trigger was the account's starter lot's
    /// main entry (step ⑥½): not that account's draft.
    mains: &'a BTreeSet<(String, String)>,
    /// The candidates as the scan left them, before any account's planning
    /// moved one — what a paper account plans against; `None` without paper
    /// accounts.
    triggered: Option<&'a CandidateRegistry>,
}

/// Protective exits first, then every other exit, each group in the order it
/// was decided.
/// A person's sell as management places it ([`super::manage::HumanSell`]), from a protective
/// handoff's order fields (§9-3): the limit at its own scale, the time in force.
fn human_sell(
    order: &stock_runtime::human::HumanOrder,
) -> std::result::Result<super::manage::HumanSell, stock_domain::error::DomainError> {
    use stock_runtime::human::HumanTif;
    Ok(super::manage::HumanSell {
        limit: order
            .limit_price
            .map(|limit| Price::new(limit.raw(), limit.scale()))
            .transpose()?,
        tif: match order.tif {
            HumanTif::Day => stock_execution::TimeInForce::Day,
            HumanTif::Opg => stock_execution::TimeInForce::Opg,
            HumanTif::Cls => stock_execution::TimeInForce::Cls,
        },
    })
}

fn protective_first(mut exits: Vec<ExecutionPlan>) -> Vec<ExecutionPlan> {
    exits.sort_by_key(|plan| plan.purpose != Purpose::ProtectiveExit);
    exits
}

impl Runner {
    // ── boot ─────────────────────────────────────────────────────────────────

    /// Boots the runner on `host` at `now` (module doc, "Boot").
    ///
    /// `host` is `&mut` for `note_state_recovered`, the one write boot does;
    /// every other call is a read. Refused: another mode than Shadow, no
    /// account, two accounts of one market, a fee schedule of another market,
    /// a blank release identity or trial provenance, a non-positive quote
    /// tolerance, an account the runtime never initialized, a lake feed, a
    /// tail or a daily feed without a lake root, a daily feed or a tail of a
    /// market no account trades or two of one market, a lake feed on a tail's
    /// route, a daily feed whose month and the month before hold no committed
    /// generation, a source name taken twice or reserved, and a weekly
    /// roll-up or a derivation common truth or the bar store cannot run.
    pub fn boot(host: &mut HostService, config: RunnerConfig, now: Time) -> Result<Runner> {
        Self::boot_traced(host, config, now, &mut |_| {})
    }

    /// [`Runner::boot`], naming each boot stage to `trace` as it completes
    /// (`crate::local` times them; the runner reads no clock of its own).
    pub fn boot_traced(
        host: &mut HostService,
        config: RunnerConfig,
        now: Time,
        trace: &mut dyn FnMut(&'static str),
    ) -> Result<Runner> {
        Self::boot_with_paper(host, config, Vec::new(), now, trace)
    }

    /// [`Runner::boot_traced`] with `paper` planned beside the Shadow
    /// accounts (module doc, "Paper accounts"). Refused besides: a paper
    /// account of a market no Shadow account trades, a label taken twice or a
    /// Shadow account's, a fee schedule of another market, and an account the
    /// runtime never initialized (its ledger is opened before the boot, as a
    /// Shadow account's is).
    pub fn boot_with_paper(
        host: &mut HostService,
        mut config: RunnerConfig,
        paper: Vec<RunnerPaperAccount>,
        now: Time,
        trace: &mut dyn FnMut(&'static str),
    ) -> Result<Runner> {
        if config.mode != ExecutionMode::Shadow {
            return Err(HostError::Contract("the runner runs Shadow only"));
        }
        if config.release_identity.trim().is_empty() {
            return Err(HostError::Contract("the runner needs a release identity"));
        }
        let provenance = &config.trial;
        if [
            &provenance.universe_snapshot,
            &provenance.corporate_action_revision,
            &provenance.execution_model_version,
            &provenance.preregistered_change_axis,
        ]
        .iter()
        .any(|axis| axis.trim().is_empty())
        {
            return Err(HostError::Contract(
                "every axis of the trial provenance is stated",
            ));
        }
        if config.quote_max_age_ns <= 0 {
            return Err(HostError::Contract("the quote tolerance must be positive"));
        }
        let mut markets = BTreeSet::new();
        let mut accounts = Vec::with_capacity(config.accounts.len());
        for account in std::mem::take(&mut config.accounts) {
            if !markets.insert(account.key.market().code()) {
                return Err(HostError::Contract("one account per market"));
            }
            if account.fees.market() != account.key.market() {
                return Err(HostError::Contract(
                    "an account's fee schedule is another market's",
                ));
            }
            accounts.push(Account {
                policy: PlanPolicy::v1(account.fees, config.quote_max_age_ns)
                    .map_err(composition)?,
                key: account.key,
                mode: ExecutionMode::Shadow,
                tradable: None,
                live_caps: None,
                venue: None,
            });
        }
        // The paper accounts after every Shadow account: each tick plans the
        // Shadow accounts first, so a paper batch never takes the outbox room
        // a Shadow decision needed.
        for account in paper {
            let admitted = paper_account(&accounts, account, config.quote_max_age_ns)?;
            accounts.push(admitted);
        }
        // A market's feeds may come before its account: a paper account's ledger opens at the
        // broker's first usable deposit (`Runner::admit_paper`), after the boot.
        for account in &accounts {
            markets.insert(account.key.market().code());
        }
        let mut daily_markets = BTreeSet::new();
        for feed in &config.daily_feeds {
            if !daily_markets.insert(feed.market.code()) {
                return Err(HostError::Contract("one daily feed per market"));
            }
        }
        let mut tail_markets = BTreeSet::new();
        for tail in &config.tails {
            if TailTape::of(tail.timeframe).is_none() {
                return Err(HostError::Contract("a tail follows an S1 or an M1 tape"));
            }
            if !tail_markets.insert((tail.market.code(), tail.timeframe.code())) {
                return Err(HostError::Contract("one tail per market and tape"));
            }
            // Two sources of one route's prints: every bar would arrive twice.
            if config.feeds.iter().any(|feed| feed.route == tail.route) {
                return Err(HostError::Contract(
                    "a lake feed replays the route a tail follows",
                ));
            }
        }
        let ctx = crate::packages::context(now.unix_ns)
            .map_err(|error| composition(format!("compile context: {error}")))?;
        let active = host.active_set(&ctx)?;
        let capabilities = capability::builtin();
        let state = host.runner_state()?;
        let mut openings = BTreeMap::new();
        for account in &accounts {
            let view = host.capital_view(&account.key, now)?;
            openings.insert(account.key.account_id().to_owned(), view);
        }
        trace("state_read");

        let boot =
            BootInputs::load(&config.boot.bytes, &config.boot.sha256).map_err(composition)?;
        let queue_capacity = boot.config().queue_capacity;
        let mut bars = BarStore::from_capabilities(&capabilities);
        // One calendar per market: of its accounts and of its feeds (an account admitted later
        // trades a market its feeds already follow).
        let mut calendar_markets: Vec<MarketId> = Vec::new();
        for market in accounts
            .iter()
            .map(|account| account.key.market())
            .chain(config.daily_feeds.iter().map(|feed| feed.market))
            .chain(config.tails.iter().map(|tail| tail.market))
        {
            if !calendar_markets.contains(&market) {
                calendar_markets.push(market);
            }
        }
        for market in &calendar_markets {
            bars = bars
                .with_calendar(boot.calendar_handle(*market))
                .map_err(composition)?;
        }
        for (timeframe, depth) in lane_depths(&active)
            .into_iter()
            .chain(ladder_lane_depths(&active))
            .chain(setup_trigger_depths(&active))
        {
            if bars.capacity(timeframe).is_none_or(|held| held < depth) {
                bars = bars.with_capacity(timeframe, depth).map_err(composition)?;
            }
        }
        // The S04 grade's history (`derive_grade.rs` "The history it needs"):
        // the factor window's sessions, deeper than any package declares.
        if let Some(depth) = grade_daily_depth(&active, &accounts)
            && bars.capacity(Timeframe::D1).is_none_or(|held| held < depth)
        {
            bars = bars
                .with_capacity(Timeframe::D1, depth)
                .map_err(composition)?;
        }
        // What the derived facts read is a capacity, not a warmup
        // ([`derived_lane_floors`]): without it a deployment of setup packages
        // alone (no S04 grade depth above it) is refused by `Derivation::new`.
        for (timeframe, floor) in derived_lane_floors(&config.derivations.facts) {
            if bars.capacity(timeframe).is_none_or(|held| held < floor) {
                bars = bars.with_capacity(timeframe, floor).map_err(composition)?;
            }
        }
        let critical = critical_capabilities(&boot, &active, &accounts, &config.tails);
        // The restore books that read the lake alone, read beside what follows until the boot
        // takes them below (`RestoreBooks`, DESK-1101 P3-4).
        let restore_books = RestoreBooks::spawn(&config, &calendar_markets, &boot, now);

        if !config.history.is_empty() {
            let root = config
                .lake_root
                .as_deref()
                .ok_or(HostError::Contract("lake history needs a lake root"))?;
            let scratch =
                BootInputs::load(&config.boot.bytes, &config.boot.sha256).map_err(composition)?;
            warm_history(
                scratch,
                config.bar_lanes.as_ref(),
                root,
                &config.history,
                &mut bars,
            )?;
        }
        trace("lake_history");

        // Today: from local midnight in every account's and every tail's market — where today's
        // tape the boot seeds starts (module doc, "Boot" step 3).
        let mut window = i64::MAX;
        for market in accounts
            .iter()
            .map(|account| account.key.market())
            .chain(config.tails.iter().map(|tail| tail.market))
        {
            window = window.min(day_start(market, now.unix_ns)?);
        }
        let start = window.min(now.unix_ns);
        // The daily history knowable at the boot's instant (module doc, "Boot" step 2): every
        // boot is a first boot (generation 29 keeps no journal of what an earlier runner held).
        let backfill_until_ns = now.unix_ns;
        // A market whose daily history the lake restated after that instant
        // is taken at the boot's instant instead ("Boot" step 2).
        let restated_markets = match config.daily.as_mut() {
            Some(daily) => {
                daily
                    .warm(&mut bars, backfill_until_ns, now.unix_ns)?
                    .restated
            }
            None => BTreeSet::new(),
        };
        trace("daily_backfill");
        let mut truth = RuntimeComposition::new(
            boot,
            Time {
                monotonic_ns: start,
                unix_ns: start,
            },
        )
        .map_err(composition)?;
        if let Some(lanes) = &config.bar_lanes {
            truth = truth
                .with_bar_lanes_by_market(&lanes.timeframes, lanes.policy, &lanes.sources)
                .map_err(composition)?;
        }
        if config.derivations.weekly_from_daily {
            truth = truth.with_weekly_from_daily().map_err(composition)?;
        }
        let mut derivation = None;
        if !config.derivations.facts.is_empty() {
            truth = truth
                .with_derived_facts(&config.derivations.facts)
                .map_err(composition)?;
            let mut derived = Derivation::new(&truth, &bars, config.derivations.tape_from_ns)
                .and_then(|derivation| derivation.with_benchmarks(&config.derivations.benchmarks))
                .map(|derivation| {
                    derivation.with_board_benchmarks(&config.derivations.board_benchmarks)
                })
                .map(|derivation| {
                    // The breadth's universe: every daily feed's instruments, the
                    // board benchmarks left out (an index is not a member).
                    let universe: Vec<(MarketId, BTreeSet<String>)> = config
                        .daily_feeds
                        .iter()
                        .map(|feed| {
                            let members = feed
                                .instruments
                                .iter()
                                .filter(|id| {
                                    !config
                                        .derivations
                                        .board_benchmarks
                                        .iter()
                                        .any(|(_, _, board)| board == *id)
                                })
                                .cloned()
                                .collect();
                            (feed.market, members)
                        })
                        .collect();
                    derivation.with_regime_universe(&universe)
                })
                .and_then(|derivation| {
                    derivation.with_acc_inputs(config.derivations.acc_inputs.clone())
                })
                .map(|derivation| derivation.with_regular_session_values(config.lake_root.clone()))
                .map(|derivation| derivation.with_volume_profiles(config.lake_root.clone()))
                .map_err(composition)?;
            // The KR setups' regular-session days (`derive.rs`, "Setups"), read before today's
            // seed derives: each seeded instant reads the days knowable then. A
            // lake that cannot be read is every day unknown (no KR window that reads one is
            // judged), reported by the first probe (`REGULAR_SESSION_VALUES_NOT_READ`).
            let _reported_by_the_first_probe = derived.refresh_regular_session_values();
            // The stored session profiles (`derive.rs`, "Confluence"), likewise before the seed;
            // a failure is the confluence's `vp_evidence_cause` and the first probe's
            // `VOLUME_PROFILES_NOT_READ`.
            let _reported_by_the_first_probe = derived.refresh_volume_profiles();
            // Every snapshot on disk now: today's seed derives today's
            // grades at the seeded instants, each against the snapshot
            // admissible then (`acc_inputs.rs`). A directory that cannot be
            // listed is not a boot refusal — no snapshot is no grade — and the
            // first tick's probe lists it again and reports why
            // (`ACC_INPUTS_NOT_READ`).
            let _reported_by_the_first_probe = derived.refresh_acc_inputs(now.unix_ns);
            derivation = Some(derived);
        }
        trace("derivation");

        let mut sources = BTreeMap::new();
        for feed in &config.feeds {
            let root = config
                .lake_root
                .as_deref()
                .ok_or(HostError::Contract("a lake feed needs a lake root"))?;
            let source = LakeReplaySource::open(
                root,
                &feed.partition,
                &feed.route,
                feed.provider.clone(),
                feed.ingest,
            )
            .map_err(composition)?;
            insert_source(
                &mut sources,
                format!("{LAKE_PREFIX}{}", feed.partition),
                Feed::Pinned(Box::new(source)),
                None,
            )?;
        }
        for feed in &config.tails {
            let root = config
                .lake_root
                .as_deref()
                .ok_or(HostError::Contract("a tail needs a lake root"))?;
            let tape = TailTape::of(feed.timeframe)
                .ok_or(HostError::Contract("a tail follows an S1 or an M1 tape"))?;
            let tail = LakeTailSource::open_tape(
                root,
                feed.market,
                &feed.route,
                feed.provider.clone(),
                truth.calendar_handle(feed.market),
                tape,
            )
            .map_err(composition)?;
            // The prints' tail keeps the name it always had.
            let name = match tape {
                TailTape::Prints => format!("{TAIL_PREFIX}{}", feed.market.code()),
                TailTape::RestMinutes => format!(
                    "{TAIL_PREFIX}{}:{}",
                    feed.market.code(),
                    feed.timeframe.code()
                ),
            };
            insert_source(&mut sources, name, Feed::Tail(Box::new(tail)), None)?;
        }
        // The daily feeds taken from their first fact, by source name, and
        // their routes ("Boot" step 2, a restated history).
        let mut restated = BTreeMap::new();
        for feed in &config.daily_feeds {
            let root = config
                .lake_root
                .as_deref()
                .ok_or(HostError::Contract("a daily feed needs a lake root"))?;
            let (source, daily) = open_daily(root, feed, truth.boot.calendar(feed.market), now)?;
            let previous = open_daily_previous(
                root,
                feed,
                truth.boot.calendar(feed.market),
                now,
                &daily.partition,
            )?;
            let mut opened = vec![(
                format!("{DAILY_PREFIX}{}", feed.market.code()),
                source,
                daily,
            )];
            if let Some((source, daily)) = previous {
                // HISTORY sorts before KR/US when generation commit clocks
                // tie: older sessions must precede the current month's.
                opened.push((
                    format!(
                        "{DAILY_PREFIX}HISTORY:{}:{}",
                        feed.market.code(),
                        daily.partition
                    ),
                    source,
                    daily,
                ));
            }
            for (name, source, daily) in opened {
                // Sessions the generation states NO_TRADE age the D1 capability
                // like a bar of them would (`lake_daily.rs`, "Coverage").
                truth
                    .cover(&feed.route, source.covered_sessions())
                    .map_err(composition)?;
                // Rows the conversion refused: contained to their instruments
                // in the store, and said (`lake_daily.rs`, "A refused row").
                RefusedRow::refuse_in(source.refused(), feed.market, &mut bars);
                log_provisional(&name, &daily.partition, source.provisional());
                if !source.refused().is_empty() {
                    eprintln!(
                        "{}",
                        serde_json::json!({
                            "event": "DAILY_ROW_REFUSED",
                            "source": name,
                            "partition": daily.partition,
                            "refused": RefusedRow::summary(source.refused()),
                        })
                    );
                }
                // The history was restated (`lake_daily.rs` `LakeDailyBackfill::backfill_as_of`):
                // reported ([`Runner::restated_daily`]). Every daily feed starts from its first
                // fact at every boot, so a restated one does too.
                if feed.ingest == IngestClock::GenerationCommit
                    && restated_markets.contains(feed.market.code())
                {
                    restated.insert(name.clone(), feed.route.clone());
                }
                insert_source(
                    &mut sources,
                    name,
                    Feed::Pinned(Box::new(source)),
                    Some(daily),
                )?;
            }
        }
        for named in std::mem::take(&mut config.sources) {
            if named.name.trim().is_empty()
                || named.name == BACKLOG_SOURCE
                || named.name == CALENDAR_SOURCE
                || named.name.starts_with(LAKE_PREFIX)
                || named.name.starts_with(DAILY_PREFIX)
                || named.name.starts_with(TAIL_PREFIX)
            {
                return Err(HostError::Contract("a source name is blank or reserved"));
            }
            insert_source(&mut sources, named.name, Feed::Pinned(named.source), None)?;
        }
        trace("sources");
        let scan = restore_scan(&active, &capabilities, &state)?;
        let planned: BTreeSet<String> = accounts
            .iter()
            .map(|account| account.key.account_id().to_owned())
            .collect();
        let manage = restore_manage(&active, &state, &planned)?;
        trace("restore.scan_manage");
        // Where the last commit left the runner in `execution_events` (`runner_cursor`); before
        // any commit moved it, the lowest applied cursor of the position rows.
        let execution_cursor = state.execution_cursor.unwrap_or_else(|| {
            state
                .positions
                .iter()
                .map(|stored| stored.applied_cursor)
                .min()
                .unwrap_or(0)
        });

        let catch_up = sources
            .iter()
            .filter(|(_, slot)| slot.daily.is_some())
            .map(|(name, _)| name.clone())
            .collect();
        // Every reference row on disk now: today's seed grades at its
        // instants against the rows knowable then
        // (`derive_reference.rs`). A lake that cannot be read is not a boot
        // refusal — no row is no sector and no cap, undecided — and the first
        // tick's probe reads it again and reports why
        // (`REFERENCE_NOT_READ`).
        // Read beside the backfill since the boot's start (`RestoreBooks`): taken here, where each
        // was read before, in the same order.
        let RestoreBooks {
            references,
            price_basis,
            lake_inputs,
            regime_basis,
        } = restore_books.join();
        let mut grades = GradeBook::default();
        let markets: Vec<MarketId> = calendar_markets.clone();
        if let Some(book) = references {
            grades = grades.with_references(book);
        }
        trace("restore.references");
        // The corporate-action price basis the grade reads its lanes on
        // (`derive_basis.rs`): the ledger and the bar sources of the lake
        // root, read before today's seed grades — each seeded
        // instant reads the rows knowable then (`PriceBasisBook::stamp`). No
        // ledger is every lane its stored series, bit for bit; a lake that
        // cannot be read is the same, and the probe reports why
        // (`PRICE_BASIS_NOT_READ`).
        if let Some(basis) = price_basis {
            grades = grades.with_price_basis(basis);
        }
        trace("restore.price_basis");
        // The DAT-24 inputs (`runner_inputs.rs`): read before today's
        // seed — every seeded instant reads the rows knowable then; a lake
        // that cannot be read is no row (unknown), reported by the first
        // probe (`LAKE_INPUTS_NOT_READ`).
        // The analysis lake: the KR story news counted at the decision (`runner_inputs.rs`,
        // "KR story news").
        trace("restore.lake_inputs");
        // The official values beside the bars that carry none
        // (`daily_values.rs`): a lake that cannot be read is no value — a bar
        // without its own stays unofficial — reported by the first probe
        // (`DAILY_VALUES_NOT_READ`).
        // The runner's window (`daily_values.rs`, "The runner's window").
        let mut daily_values = DailyValueBook::from_lake(config.lake_root.clone());
        let _reported_by_the_first_probe = daily_values.refresh_since(&markets, |market| {
            super::daily_values::runner_values_since(
                truth.boot.calendar(market),
                local_date_of(market, now.unix_ns),
            )
        });
        grades = grades.with_daily_values(daily_values);
        trace("restore.daily_values");
        // The US regime bases' bars (`regime_basis.rs`), which only the
        // planner's sizing reads (no derivation today's seed runs):
        // a lake that cannot be read is no bar (the basis not ready),
        // reported by the first probe (`REGIME_BASIS_NOT_READ`) — read with the
        // books above.
        trace("restore.regime_basis");
        // Every daily feed's instruments — the deployment's universe of each market and its
        // benchmarks: an open candidate on none of them is retired at the end of the boot
        // ([`Runner::retire_unmapped`]).
        let universe: BTreeSet<String> = config
            .daily_feeds
            .iter()
            .flat_map(|feed| feed.instruments.iter().cloned())
            .collect();
        // The markets whose daily feed names its universe — the retirement runs only when every
        // market the runner trades has one (a market without a feed knows no universe).
        let fed: Vec<MarketId> = config
            .daily_feeds
            .iter()
            .filter(|feed| !feed.instruments.is_empty())
            .map(|feed| feed.market)
            .collect();
        // The intraday seeds: the daily backfill's instruments per market,
        // the same lake root (`lake_intraday.rs`).
        let intraday_seeds: Vec<IntradayHistory> = match &config.lake_root {
            Some(root) => config
                .daily_feeds
                .iter()
                .map(|feed| IntradayHistory {
                    root: root.clone(),
                    market: feed.market,
                    instruments: feed.instruments.clone(),
                })
                .collect(),
            None => Vec::new(),
        };
        // The past sessions' regular totals (`regular_sessions.rs`): read
        // before today's seed — a seeded session is measured against
        // what was knowable at its open; a lake that cannot be read is no day
        // (every input not ready), reported by the first probe
        // (`REGULAR_SESSIONS_NOT_READ`).
        let mut regular = RegularSessionBook::with_cache(config.derivations.regular_cache.clone());
        // What the boot read (and took from the cache), reported by the first
        // tick; a refusal is reported by the first probe's own read.
        let mut regular_booted = Vec::new();
        if let Some(root) = &config.lake_root {
            for market in &markets {
                if let Ok(read) = regular.refresh(root, *market, truth.boot.calendar(*market), now)
                    && !read.is_quiet()
                {
                    regular_booted.push((*market, read));
                }
            }
        }
        trace("restore.regular_sessions");
        // Before the literal: `lake_root: config.lake_root` moves it there.
        let extended = super::extended_tape::ExtendedTapeBook::from_lake(config.lake_root.clone());
        let rest_coverage =
            super::rest_coverage::RestCoverageBook::from_lake(config.lake_root.clone());
        let kr_flow = super::kr_flow::KrFlowBook::from_lake(config.lake_root.clone());
        let quote_max_age_ns = config.quote_max_age_ns;
        // The tape each market's lanes are built from (`LaneDeclaration::sources`, `S1` when the
        // market is absent): what today's seed takes whole.
        let lane_tapes: BTreeMap<&'static str, Timeframe> = config
            .bar_lanes
            .as_ref()
            .map(|lanes| {
                lanes
                    .sources
                    .iter()
                    .map(|(market, tape)| (market.code(), *tape))
                    .collect()
            })
            .unwrap_or_default();
        let mut runner = Runner {
            accounts,
            quote_max_age_ns,
            mode: config.mode,
            active,
            capabilities,
            composition: truth,
            derivation,
            queue_capacity,
            bars,
            scan,
            manage,
            seq: state.issued_seq,
            committed_seq: state.issued_seq,
            tick_seq: state.last_tick_seq,
            sources,
            lake_root: config.lake_root,
            daily_probed_ns: Some(now.monotonic_ns),
            inputs: config.inputs,
            quotes: config.quotes,
            committed: committed_records(&state),
            settled_candidates: HashSet::new(),
            candidate_versions: candidate_versions(&state),
            position_versions: position_versions(&state),
            judge_views: judge_views_of(&state),
            lot_freezes: BTreeMap::new(),
            list_previews: BTreeMap::new(),
            list_view_facts: BTreeMap::new(),
            list_view_unread: BTreeMap::new(),
            basis_moves: BTreeMap::new(),
            rank_basis: BTreeMap::new(),
            rank_cache: std::sync::Mutex::new(rank::RankCache::default()),
            execution_cursor,
            stuck_restated: false,
            leg_refusals_read: false,
            families: families_of(&state),
            markets: BTreeMap::new(),
            floors_set: Vec::new(),
            regular,
            kr_x1: BTreeMap::new(),
            held_floors: BTreeMap::new(),
            x1_set: Vec::new(),
            inputs_set: Vec::new(),
            regular_read: regular_booted,
            market_events: BTreeMap::new(),
            rs_member_returns: std::sync::Mutex::new(BTreeMap::new()),
            sector_peers_memo: std::sync::Mutex::new(BTreeMap::new()),
            lane_causes: None,
            universe_refresh: None,
            view_atr: BTreeMap::new(),
            setup_lines: BTreeMap::new(),
            setup_watch: BTreeMap::new(),
            rebuy_watch: BTreeMap::new(),
            junk_census: BTreeMap::new(),
            band_statements: BTreeMap::new(),
            human_claims: BTreeMap::new(),
            truth_holds: BTreeMap::new(),
            paper_truth_lapsed: BTreeMap::new(),
            resting_policy: RestingPolicy::default(),
            entry_atr_tried: BTreeSet::new(),
            pass_seen: resting::PassSeen::new(),
            cash_waits: resting::CashWaits::new(),
            pass_accounts: BTreeMap::new(),
            pre_open: resting::PreOpenState::default(),
            mid_tick_every: MID_TICK_PUMP_EVERY,
            disclosure_exits: disclosure::ExitMemo::default(),
            critical,
            closes: BTreeMap::new(),
            backlog: VecDeque::new(),
            pending: None,
            corporate_blocks: BTreeMap::new(),
            restate_refusals: BTreeMap::new(),
            holding_confirm: confirm::HoldingConfirm::default(),
            qty_diverged: BTreeMap::new(),
            notes: super::lot_notes::NoteBook::default(),
            exits_first: false,
            boot_views_due: true,
            followups: BTreeSet::new(),
            boot_ns: now.unix_ns,
            catch_up,
            withheld: BTreeSet::new(),
            restated_daily: restated,
            resync_due: false,
            marks: MarkBook::default(),
            declared_markets: BTreeMap::new(),
            grades,
            lake_inputs,
            seeds_logged: BTreeSet::new(),
            kr_flow,
            extended,
            rest_coverage,
            regime_basis,
            setup_priority: config.derivations.setup_priority.clone(),
            universe_gate: UniverseGate::default(),
            watch_gate: BTreeMap::new(),
            rank_snapshot_ns: BTreeMap::new(),
            judge_lag_seen: BTreeMap::new(),
            discovery_faults_seen: (None, BTreeSet::new()),
            rank_book: super::ranks::RankBook::no_source(MarketId::Kr),
            us_rank_book: super::ranks::RankBook::no_source(MarketId::Us),
            sector_index_book: super::sector_index::SectorIndexBook::no_source(),
            us_sector_index_book: super::sector_index::SectorIndexBook::no_source(),
            sector_members_memo: std::sync::Mutex::new(None),
            intraday_seeds,
            intraday_seeded: BTreeMap::new(),
            intraday_drain_due: false,
            gate_preview: None,
            funding_stated: BTreeMap::new(),
            daily_loss_ppm: DAILY_LOSS_LIMIT_PPM,
            loss_since: std::sync::Mutex::new(BTreeMap::new()),
            day_book: super::day_book::DayBook::from_rows(&state.day_candidates, &state.day_names),
            card_tape: super::card_tape::CardTape::new(config.derivations.analysis_lake.clone()),
        };
        runner
            .manage
            .set_primary_accounts(primary_accounts(&runner.accounts));
        // FIX-1025 B10: the lots the file holds closed, each noted closed (before notes, when it
        // has no EXIT) in the first commit and dropped at a close after it (`lot_notes.rs`).
        runner.notes = super::lot_notes::NoteBook::seed(&runner.manage, now.unix_ns);
        trace("restore");
        runner.seed_today(now, &lane_tapes, start)?;
        trace("today_seed");
        // After today's seed: a lane the seed already filled takes only
        // older intervals, and a route with a sample takes none
        // (`lake_intraday.rs`, "Into the bar store", "Into common truth").
        runner.seed_intraday_due(now, true)?;
        trace("intraday_seed");
        runner.release_unplanned(&openings, now)?;
        runner.retire_orphans(now)?;
        runner.retire_unmapped(&universe, &fed, now)?;
        host.note_state_recovered(now)?;
        trace("recovered");
        Ok(runner)
    }

    /// Today's market inputs up to the boot (module doc, "Boot" step 3; FIX-1025 B2 — no
    /// journal): every source but the daily feeds is read at the boot instant and every input it
    /// holds due by then is taken now, before the first tick, so the ticks take only what comes
    /// after the boot. Of a tail, the tape a market's lanes are built from (`lane_tapes`, `S1`
    /// when absent) is applied whole and of the other tape only each instrument's newest row —
    /// its sample in common truth, the rest marked taken; a lake feed or a named source is
    /// applied whole. The inputs are applied in receipt order, each at its own instant (never
    /// before `start`), and drained through the tick's own drain ([`Runner::drain_truth`]: bar
    /// store, derivation, derived facts) once per receipt second and whenever the queue hands
    /// facts back — what ticks following the tape live do — deciding nothing: the decisions are
    /// the stored rows'. A refused input is counted, as a tick reports one; a tail that cannot be
    /// read is said and seeds what it read. `SHADOW_SEED_PROGRESS` once a minute and
    /// `SHADOW_SEED_DONE` at the end say how far it is and what it spent.
    fn seed_today(
        &mut self,
        now: Time,
        lane_tapes: &BTreeMap<&'static str, Timeframe>,
        start: i64,
    ) -> Result<()> {
        let started = std::time::Instant::now();
        let mut progress = SeedProgress::default();
        let mut whole = Vec::new();
        let mut newest: Vec<NormalizedFact> = Vec::new();
        for (name, slot) in &mut self.sources {
            if slot.daily.is_some() {
                continue;
            }
            let Feed::Tail(tail) = &mut slot.source else {
                whole.push(name.clone());
                continue;
            };
            if let Err(error) = tail.refresh(now) {
                progress.unread.push(format!("{name}: {error}"));
            }
            let lanes = lane_tapes
                .get(tail.market().code())
                .copied()
                .unwrap_or(Timeframe::S1);
            if tail.timeframe() == lanes {
                whole.push(name.clone());
                continue;
            }
            let mut latest: BTreeMap<String, NormalizedFact> = BTreeMap::new();
            while let Some(input) = tail.next(now).map_err(composition)? {
                slot.next += 1;
                let RuntimeInput::Fact { fact } = input else {
                    continue;
                };
                progress.taken += 1;
                let newer = latest.get(&fact.instrument).is_none_or(|held| {
                    (held.occurred_at_ns, held.revision) < (fact.occurred_at_ns, fact.revision)
                });
                if newer {
                    latest.insert(fact.instrument.clone(), fact);
                }
            }
            newest.extend(latest.into_values());
        }
        newest.sort_by_key(|fact| fact.ingested_at_ns);
        let mut newest: VecDeque<NormalizedFact> = newest.into();
        let mut refusals = Vec::new();
        let mut clock = start;
        let mut pending: Option<i64> = None;
        let mut last_note = started;
        // The session closes due at the boot, each at its instant (`Runner::close_due`): what the
        // uninterrupted runner's ticks applied once its sources were drained past them.
        let mut closes: VecDeque<(i64, MarketId)> = {
            let mut markets: Vec<MarketId> = Vec::new();
            for account in &self.accounts {
                let market = account.key.market();
                if !markets.contains(&market) {
                    markets.push(market);
                }
            }
            let mut due = Vec::new();
            for market in markets {
                if let Some(close) = self.close_due(market, now)? {
                    due.push((close, market));
                }
            }
            due.sort_by_key(|(close, market)| (*close, market.code()));
            due.into()
        };
        loop {
            // The next input by its instant: a whole source's head, or the next newest row.
            let mut pick: Option<(i64, Option<String>)> = None;
            for name in &whole {
                let Some(slot) = self.sources.get_mut(name) else {
                    continue;
                };
                if slot.head.is_none() {
                    slot.head = slot.source.next(now).map_err(composition)?;
                }
                if let Some(input) = &slot.head {
                    let at = input_instant(input, now);
                    if at <= now.unix_ns && pick.as_ref().is_none_or(|(held, _)| at < *held) {
                        pick = Some((at, Some(name.clone())));
                    }
                }
            }
            if let Some(fact) = newest.front()
                && pick
                    .as_ref()
                    .is_none_or(|(held, _)| fact.ingested_at_ns < *held)
            {
                pick = Some((fact.ingested_at_ns, None));
            }
            // A close goes after every input received at or before it.
            let close = closes
                .front()
                .copied()
                .filter(|(at, _)| pick.as_ref().is_none_or(|(held, _)| at < held));
            let (instant, input) = if let Some((session_close_ns, market)) = close {
                closes.pop_front();
                (
                    session_close_ns,
                    RuntimeInput::SessionClose {
                        market,
                        session_close_ns,
                    },
                )
            } else {
                match pick {
                    None => break,
                    Some((at, None)) => match newest.pop_front() {
                        Some(fact) => (at, RuntimeInput::Fact { fact }),
                        None => break,
                    },
                    Some((at, Some(name))) => {
                        let Some(slot) = self.sources.get_mut(&name) else {
                            break;
                        };
                        let Some(input) = slot.head.take() else {
                            continue;
                        };
                        slot.next += 1;
                        if let RuntimeInput::Fact { fact } = &input {
                            slot.watermark_ns =
                                Some(slot.watermark_ns.map_or(fact.available_at_ns, |mark| {
                                    mark.max(fact.available_at_ns)
                                }));
                        }
                        (at, input)
                    }
                }
            };
            // One drain per receipt second, as ticks a second apart drain.
            let second = instant.div_euclid(1_000_000_000);
            if pending.is_some_and(|held| held != second) {
                self.seed_drain(clock, &mut refusals, &mut progress)?;
            }
            clock = clock.max(instant);
            let at = Time {
                monotonic_ns: clock,
                unix_ns: clock,
            };
            progress.inputs += 1;
            progress.reached_at_ns = clock;
            let part = std::time::Instant::now();
            let mut queue = VecDeque::from([input]);
            let mut drained = false;
            while let Some(input) = queue.pop_front() {
                if let RuntimeInput::SessionClose {
                    market,
                    session_close_ns,
                } = &input
                {
                    let (market, close) = (*market, *session_close_ns);
                    if self.composition.apply(input, at).is_ok() {
                        self.closes.insert(market.code().to_owned(), close);
                    } else {
                        progress.refused += 1;
                    }
                    continue;
                }
                match self.composition.apply(input, at) {
                    Ok(returned) if returned.is_empty() => drained = false,
                    Ok(returned) => {
                        // A full queue: drain it and offer the facts again, once.
                        if drained {
                            return Err(composition("a drained queue refused a seeded fact again"));
                        }
                        self.seed_drain(clock, &mut refusals, &mut progress)?;
                        drained = true;
                        for fact in returned.into_iter().rev() {
                            queue.push_front(RuntimeInput::Fact { fact });
                        }
                    }
                    Err(error) => {
                        progress.refused += 1;
                        if refusals.len() < SEED_REASONS_KEPT {
                            refusals.push(format!("composition.apply: INPUT_REFUSED: {error}"));
                        }
                    }
                }
            }
            progress.apply_ns += part.elapsed().as_nanos();
            pending = Some(second);
            if last_note.elapsed() >= std::time::Duration::from_secs(60) {
                last_note = std::time::Instant::now();
                progress.sweeps = self.composition.sweep_counts();
                progress.note(
                    "SHADOW_SEED_PROGRESS",
                    start,
                    now.unix_ns,
                    started,
                    &refusals,
                );
            }
        }
        if pending.is_some() {
            self.seed_drain(clock, &mut refusals, &mut progress)?;
        }
        progress.sweeps = self.composition.sweep_counts();
        progress.note("SHADOW_SEED_DONE", start, now.unix_ns, started, &refusals);
        Ok(())
    }

    /// One drain of [`Runner::seed_today`] at `clock`, deciding nothing.
    fn seed_drain(
        &mut self,
        clock: i64,
        refusals: &mut Vec<String>,
        progress: &mut SeedProgress,
    ) -> Result<()> {
        let at = Time {
            monotonic_ns: clock,
            unix_ns: clock,
        };
        let part = std::time::Instant::now();
        let mut said = Vec::new();
        let observed = self.drain_truth(at, &mut said, &mut || Ok(()))?;
        progress.drain_ns += part.elapsed().as_nanos();
        for (sum, spent) in progress.drain_parts_ns.iter_mut().zip(observed.spent_ns) {
            *sum += spent;
        }
        progress.drained += 1;
        progress.views += observed.views.len() as u64;
        progress.refused += said.len() as u64;
        let room = SEED_REASONS_KEPT.saturating_sub(refusals.len());
        refusals.extend(said.into_iter().take(room));
        Ok(())
    }

    /// Lead 46 2026-10-13: the Shadow batch's triggers the gate table held —
    /// refused only because their instrument's broker truth was not fresh
    /// (`g11h`: lapsed, missing, recovering) or (CODEMAP A8) only because
    /// their book was not usable (`g15h`: absent, stale, unhealthy), within
    /// [`TRUTH_HOLD_NS`] of the first hold ([`PlanBatch::held`], no row and no
    /// release) — stay `TRIGGERED` and are judged again next tick
    /// ([`Runner::reinject_truth_holds`]) in the state they wait in. The
    /// runner's HOT demand states a triggered candidate `PENDING_ENTRY`, which
    /// execd answers first (`ReconcileTier::Entry`), so the truth the next
    /// judgement reads was made for it. Past [`TRUTH_HOLD_NS`] the table
    /// writes the refusal as it always did — row and release.
    ///
    /// Every hold ends in exactly one of: a plan, a row and its release, or a
    /// release by name — a held draft the planner found no longer that
    /// trigger (its record moved, the draft expired) is released by the
    /// table's `g0h` ([`PlanBatch::released`], [`TRUTH_HOLD_ENDED`]), and one no
    /// Shadow batch judged at a deciding tick by [`Runner::end_unjudged_holds`].
    /// Returns the candidates of `drafts` this batch judged that were or are
    /// held.
    fn hold_for_truth(
        &mut self,
        batch: &PlanBatch,
        drafts: &[EntryIntentDraft],
        views: &BTreeMap<&str, &TruthView>,
        at: Pit4,
        report: &mut TickReport,
    ) -> BTreeSet<String> {
        let now_ns = at.decision_at_ns();
        let before: BTreeSet<String> = drafts
            .iter()
            .map(|draft| draft.candidate_id.as_str().to_owned())
            .filter(|candidate| self.truth_holds.contains_key(candidate))
            .collect();
        let mut held = BTreeSet::new();
        for (candidate, state) in &batch.held {
            let Some(draft) = drafts.iter().find(|draft| &draft.candidate_id == candidate) else {
                continue;
            };
            // FIX-1021 A3: a planning-pass draft is not held — its decision is the pass's own, never
            // recorded while it waits, so a re-injected copy would name a parent its run never
            // recorded. It goes back to waiting and the pass drafts it afresh on a later tick.
            if draft
                .notes
                .iter()
                .any(|(note, _)| *note == super::plan::RESTING_DRAFT)
            {
                self.truth_holds.remove(candidate.as_str());
                self.pass_seen
                    .retain(|(_, seen), _| seen.as_str() != candidate.as_str());
                if let Err(error) = self.scan.release_trigger(candidate, TRUTH_HOLD_ENDED, at) {
                    report.refuse("scan.release_trigger", error.code(), &error);
                }
                continue;
            }
            let previous = self.truth_holds.get(candidate.as_str());
            let since_ns = previous.map_or(now_ns, |hold| hold.since_ns);
            let view = views
                .get(candidate.instrument_id())
                .map(|view| (*view).clone())
                .or_else(|| previous.and_then(|hold| hold.view.clone()));
            self.truth_holds.insert(
                candidate.as_str().to_owned(),
                TruthHold {
                    draft: draft.clone(),
                    since_ns,
                    state: *state,
                    view,
                },
            );
            held.insert(candidate.as_str().to_owned());
        }
        // A held draft the planner found no longer that trigger: nothing else
        // would move it out of TRIGGERED (`g0h`).
        for (candidate, marker) in &batch.released {
            if let Err(error) = self.scan.release_trigger(candidate, marker, at) {
                report.refuse("scan.release_trigger", error.code(), &error);
            }
        }
        for draft in drafts {
            if !held.contains(draft.candidate_id.as_str()) {
                self.truth_holds.remove(draft.candidate_id.as_str());
            }
        }
        before.into_iter().chain(held).collect()
    }

    /// The holds no Shadow batch judged at this deciding tick
    /// ([`Runner::hold_for_truth`] did not see their draft — the account's
    /// new risk was not ready, the candidate's entry was refused this
    /// session, it became a starter's main entry): released by name
    /// ([`TRUTH_HOLD_ENDED`]) while still `TRIGGERED`, never left waiting.
    fn end_unjudged_holds(&mut self, judged: &BTreeSet<String>, at: Pit4, report: &mut TickReport) {
        let unjudged: Vec<TruthHold> = self
            .truth_holds
            .iter()
            .filter(|(candidate, _)| !judged.contains(*candidate))
            .map(|(_, hold)| hold.clone())
            .collect();
        for hold in unjudged {
            self.truth_holds.remove(hold.draft.candidate_id.as_str());
            let triggered = self
                .scan
                .candidates()
                .get(&hold.draft.candidate_id)
                .is_some_and(|record| {
                    record.is_open() && record.entry() == Some(EntryState::Triggered)
                });
            if triggered
                && let Err(error) =
                    self.scan
                        .release_trigger(&hold.draft.candidate_id, TRUTH_HOLD_ENDED, at)
            {
                report.refuse("scan.release_trigger", error.code(), &error);
            }
        }
        report.truth_holds = self.truth_holds.len();
    }

    /// `WAVE2_CONTRACT` §6 at every deciding tick, after the planning: an open candidate still
    /// `TRIGGERED` that no account ordered, no row released and no hold waits on
    /// ([`Runner::hold_for_truth`]) goes back to `WATCH` under [`TRIGGER_UNPLANNED`] — the next
    /// trigger, or the planning pass's batch (`runner/resting.rs`, which plans a waiting
    /// candidate only), decides it again. 2026-11-02: since the Shadow account left the
    /// deployment (10-21) the market's paper account is its primary, and a tick whose paper
    /// account's new risk was `NOT_READY` (`BROKER_READ_STALE` for a few seconds, 09:01:15 and
    /// 09:37:59) or whose instrument was off its tradable list dropped the trigger unplanned: it
    /// stayed `TRIGGERED` all session, no order and no why_not, and held its resting seat — 44 KR
    /// candidates of the 06:58:14 tick, one new entry the whole day. Only the boot's
    /// `release_unplanned` moved such a record before.
    fn release_stranded_triggers(&mut self, at: Pit4, report: &mut TickReport) {
        let stranded: Vec<CandidateId> = self
            .scan
            .candidates()
            .iter()
            .filter(|record| {
                record.is_open()
                    && record.entry() == Some(EntryState::Triggered)
                    && !self.truth_holds.contains_key(record.id().as_str())
            })
            .map(|record| record.id().clone())
            .collect();
        for candidate in stranded {
            match self.scan.release_trigger(&candidate, TRIGGER_UNPLANNED, at) {
                Ok(_) => report
                    .triggers_unplanned
                    .push(candidate.as_str().to_owned()),
                Err(error) => report.refuse("scan.release_trigger", error.code(), &error),
            }
        }
    }

    /// The held triggers ([`Runner::hold_for_truth`]) whose candidate is still
    /// `TRIGGERED` and open join the tick's drafts as they were drafted,
    /// unless the scan drafted it again — the planner judges whether the
    /// record is still that trigger; a hold whose candidate left `TRIGGERED`
    /// (closed, released) is let go, nothing left to release.
    fn reinject_truth_holds(&mut self, drafts: &mut Vec<EntryIntentDraft>) {
        let registry = self.scan.candidates();
        self.truth_holds.retain(|_, hold| {
            registry
                .get(&hold.draft.candidate_id)
                .is_some_and(|record| {
                    record.is_open() && record.entry() == Some(EntryState::Triggered)
                })
        });
        for hold in self.truth_holds.values() {
            if !drafts
                .iter()
                .any(|draft| draft.candidate_id == hold.draft.candidate_id)
            {
                drafts.push(hold.draft.clone());
            }
        }
    }

    /// `TRIGGERED` without its intent registered goes back to `WATCH`
    /// (`WAVE2_CONTRACT` §6; the candidate machine's `r1`, `ScanRuntime::release_unplanned`);
    /// the move commits with the first tick.
    fn release_unplanned(
        &mut self,
        openings: &BTreeMap<String, CapitalView>,
        now: Time,
    ) -> Result<()> {
        let registered: BTreeSet<&str> = openings
            .values()
            .flat_map(|view| view.registered_intents.iter().map(String::as_str))
            .collect();
        let at = decision_pit(now.unix_ns)?;
        self.scan
            .release_unplanned(&registered, at)
            .map_err(|error| composition(format!("{}: {error}", error.code())))?;
        Ok(())
    }

    /// Owner 2026-10-21 (Shadow removed): an open candidate whose entry is an order or a
    /// position no managed lot carries — the retired Shadow account's, whose lots this runner
    /// no longer restores ([`restore_manage`]) — has nothing left to move it. An `ORDER_PENDING`
    /// one goes back to `WATCH` ([`ACCOUNT_RETIRED`]: its market's primary account plans it at
    /// its next trigger); an `ACTIVE` one closes `LOT_CLOSED` (its position was the retired
    /// book's). The moves commit with the first tick, as `release_unplanned`'s do.
    fn retire_orphans(&mut self, now: Time) -> Result<()> {
        let held: BTreeSet<String> = self
            .manage
            .lots()
            .filter(|lot| !lot.state().phase().is_terminal())
            .map(|lot| lot.memory().candidate_id().as_str().to_owned())
            .collect();
        let orphans: Vec<(CandidateId, EntryState)> = self
            .scan
            .candidates()
            .iter()
            .filter(|record| record.is_open() && !held.contains(record.id().as_str()))
            .filter_map(|record| match record.entry() {
                Some(state @ (EntryState::OrderPending | EntryState::Active)) => {
                    Some((record.id().clone(), state))
                }
                _ => None,
            })
            .collect();
        if orphans.is_empty() {
            return Ok(());
        }
        let at = decision_pit(now.unix_ns)?;
        for (candidate, state) in orphans {
            let moved = match state {
                EntryState::OrderPending => self
                    .scan
                    .release_order(&candidate, ACCOUNT_RETIRED, at)
                    .map(|_| ()),
                _ => self
                    .scan
                    .close_candidate(&candidate, CandidateTerminalReason::LotClosed, at)
                    .map(|_| ()),
            };
            moved.map_err(|error| composition(format!("{}: {error}", error.code())))?;
        }
        Ok(())
    }

    /// 정민님 2026-11-04 (OVERHAUL-1103 O-29): an open candidate on an instrument no daily feed
    /// reads any more — the deployment's instrument map left it out (a monthly universe that
    /// dropped it, 11-04 IBOC · MLKN · RIGL · TCBI on the US 11-02 version) — gets no view, no
    /// scenario step and no market, so nothing ever closed it: it stayed open for good, on the
    /// desk as "시장을 정하지 못한 후보". At the boot each such candidate with nothing in flight
    /// ([`unmapped_candidates`]) closes `EVIDENCE_STALE` (no evidence of it will come), noted
    /// [`INSTRUMENT_UNMAPPED`] when it has an entry machine. Only when every market the runner
    /// trades has a daily feed naming its universe (`fed`): a candidate's id names no market, so a
    /// market without one — not deployed this boot, or a feed with no instrument — would have every
    /// candidate of its own look unmapped; then nothing closes. The moves commit with the first
    /// tick, as `retire_orphans`'.
    fn retire_unmapped(
        &mut self,
        universe: &BTreeSet<String>,
        fed: &[MarketId],
        now: Time,
    ) -> Result<()> {
        if !every_market_fed(&self.markets_traded(), fed) {
            return Ok(());
        }
        let held: BTreeSet<String> = self
            .manage
            .lots()
            .filter(|lot| !lot.state().phase().is_terminal())
            .map(|lot| lot.memory().candidate_id().as_str().to_owned())
            .collect();
        let retired = unmapped_candidates(self.scan.candidates(), universe, &held);
        if retired.is_empty() {
            return Ok(());
        }
        let at = decision_pit(now.unix_ns)?;
        for (candidate, noted) in retired {
            self.scan
                .retire_candidate(
                    &candidate,
                    noted.then_some(INSTRUMENT_UNMAPPED),
                    CandidateTerminalReason::EvidenceStale,
                    at,
                )
                .map_err(|error| composition(format!("{}: {error}", error.code())))?;
        }
        Ok(())
    }

    // ── observation ──────────────────────────────────────────────────────────

    /// The market an instrument trades on: the market of the views it arrived
    /// on, or the runner's only market — a paper account beside the market's
    /// Shadow account trades no other; `None` when neither says (`hot_set.rs`
    /// lists such an instrument as unplaced).
    pub fn instrument_market(&self, instrument: &str) -> Option<MarketId> {
        self.markets
            .get(instrument)
            .copied()
            .or_else(|| self.only_market())
    }

    /// The one market every account trades, when there is one.
    fn only_market(&self) -> Option<MarketId> {
        match self.markets_traded().as_slice() {
            [only] => Some(*only),
            _ => None,
        }
    }

    /// The markets the runner trades: its accounts', one each.
    fn markets_traded(&self) -> Vec<MarketId> {
        let mut markets: Vec<MarketId> = Vec::new();
        for market in self.accounts.iter().map(|account| account.key.market()) {
            if !markets.contains(&market) {
                markets.push(market);
            }
        }
        markets
    }

    /// Whether every market the runner's accounts trade is `CLOSED` at `now` by its calendar —
    /// no regular, pre-, after-market or NXT session in which an order works or a fill comes:
    /// what the service loop paces the tick on while nothing arrives (`local.rs` `IdlePacer`,
    /// DESK-1101 P3-1). A calendar with no verdict is open; so is a runner of no account.
    pub fn sessions_closed(&self, now: Time) -> bool {
        let markets = self.markets_traded();
        let at = truth_time(now).unix_ns;
        !markets.is_empty()
            && markets.iter().all(|market| {
                matches!(
                    self.composition.boot.calendar(*market).session_state(at),
                    Ok(SessionState::Closed)
                )
            })
    }

    /// Whether a lot not closed has a protective action in flight: a sell working, an exit
    /// decided and not yet sent, a protective sell's re-issue waiting out its backoff, or
    /// execution facts waiting for its broker truth — the service loop never paces the tick
    /// while one is (`local.rs` `IdlePacer`, DESK-1101 P3-1).
    pub fn protective_in_flight(&self) -> bool {
        self.manage.lots().any(|lot| {
            let memory = lot.memory();
            !lot.state().phase().is_terminal()
                && (!memory.working_exits().is_empty()
                    || memory.x_exit().is_some()
                    || memory.reissue_after_ns().is_some()
                    || !memory.deferred().is_empty())
        })
    }

    /// Whether `account_id` is its market's primary account ([`primary_accounts`]).
    fn is_primary_account(&self, account_id: &str) -> bool {
        primary_accounts(&self.accounts).contains(account_id)
    }

    /// The account labelled `account_id`.
    fn account(&self, account_id: &str) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|account| account.key.account_id() == account_id)
    }

    /// The paper accounts' labels and modes, for the commit's hand-off
    /// ([`HostService::commit_tick_with_modes`]); empty without one.
    fn account_modes(&self) -> BTreeMap<String, ExecutionMode> {
        self.accounts
            .iter()
            .filter(|account| !account.is_shadow())
            .map(|account| (account.key.account_id().to_owned(), account.mode))
            .collect()
    }

    /// Plans `account` from the next tick on, as if it had been booted with
    /// ([`Runner::boot_with_paper`]): a paper account whose ledger the runtime
    /// opened after the boot (`plan/LIVE.md` LIVE-13 U5c — its opening cash
    /// is the broker's first usable deposit, `shadow_config::RunnerPaper`).
    /// Refused as the boot refuses it — a market no Shadow account trades, a
    /// label taken, a fee schedule of another market, a ledger the runtime
    /// never opened — and then nothing changes. A fresh ledger has no lot, no
    /// registered intent and no run, so nothing of the boot's restore is owed
    /// it: its first plan opens its run.
    pub fn admit_paper(
        &mut self,
        host: &HostService,
        account: RunnerPaperAccount,
        now: Time,
    ) -> Result<()> {
        let mut admitted = paper_account(&self.accounts, account, self.quote_max_age_ns)?;
        host.capital_view(&admitted.key, now)?;
        // FIX-1025 C1: admitted at the runner's entry grades, as every account.
        admitted.policy.entry_grades = self.resting_policy.entry_grades.clone();
        self.accounts.push(admitted);
        self.manage
            .set_primary_accounts(primary_accounts(&self.accounts));
        Ok(())
    }

    /// Plans `account` from the next tick on, beside its market's Shadow
    /// account, its plans handed off `LIMITED_LIVE` (`STAGE-BOUNDARIES.md`
    /// §9-1): refused as [`Runner::admit_paper`] refuses a paper account — a
    /// market no Shadow account trades, a label taken, another market's fees,
    /// a ledger the runtime never opened. The deployment admits it only with
    /// the live link open and declares it live with it
    /// (`HostService::declare_live_accounts`); the durable layer hands off
    /// `LIMITED_LIVE` for a declared account alone.
    ///
    /// # Errors
    ///
    /// As [`Runner::admit_paper`].
    pub fn admit_live(
        &mut self,
        host: &HostService,
        account: RunnerLiveAccount,
        now: Time,
    ) -> Result<()> {
        let mut admitted = live_account(&self.accounts, account, self.quote_max_age_ns)?;
        host.capital_view(&admitted.key, now)?;
        // FIX-1025 C1: admitted at the runner's entry grades, as every account.
        admitted.policy.entry_grades = self.resting_policy.entry_grades.clone();
        self.accounts.push(admitted);
        self.manage
            .set_primary_accounts(primary_accounts(&self.accounts));
        Ok(())
    }

    /// The accounts of this runner: each label with its market and the mode
    /// its plans are handed off under (Shadow accounts first).
    pub fn accounts(&self) -> Vec<(AccountKey, ExecutionMode)> {
        self.accounts
            .iter()
            .map(|account| (account.key.clone(), account.mode))
            .collect()
    }

    /// The cost schedule each broker account's venue books its fills with (its `fees`: a paper
    /// account's `PaperCostSchedule`, a live account's `order_fees`), by account id — what the
    /// deployment declares to the durable layer (`HostService::declare_account_fees`) so an
    /// unnamed step of the account's orders is charged the schedule's fee, not the plan's fee
    /// budget (owner 2026-10-28). A Shadow account has none: its venue names every fill.
    pub fn broker_account_fees(&self) -> Vec<(String, FeeSchedule)> {
        self.accounts
            .iter()
            .filter(|account| account.venue.is_some())
            .map(|account| {
                (
                    account.key.account_id().to_owned(),
                    account.policy.fees.clone(),
                )
            })
            .collect()
    }

    /// The scan, as it stands.
    pub fn scan(&self) -> &ScanRuntime {
        &self.scan
    }

    /// SB-47 part 2: where a name's `DATA_NOT_READY` row reads why its minute
    /// lane is missing (`lane_cause.rs`) — the tape's slot and age in a tape
    /// market, the socket's coverage elsewhere.
    pub fn set_lane_causes(&mut self, sources: super::lane_cause::LaneCauseSources) {
        self.lane_causes = Some(sources);
    }

    /// The deployment's universe as of its session per market and the morning refresh's diff
    /// file beside the shadow config ([`UniverseRefresh`]).
    pub fn set_universe_refresh(&mut self, refresh: UniverseRefresh) {
        self.universe_refresh = Some(refresh);
    }

    /// `UNIVERSE_REFRESH_PENDING` (C1-4, lead 46 2026-10-13): the deploy's diff file pins a
    /// shadow config other than the one this runner booted on — a morning refresh resolved a
    /// new universe and the restart that takes it did not happen (refused, e.g. by the memory
    /// pre-check), so the runner trades the previous list; never silent. A diff file absent is
    /// nothing to say; one unreadable is said.
    fn universe_refresh_pending(&self, report: &mut TickReport) {
        let Some(refresh) = &self.universe_refresh else {
            return;
        };
        let read = match std::fs::read(&refresh.diff_file) {
            Ok(bytes) => pending_refresh(&bytes, &refresh.booted_sha256),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => Err(error.to_string()),
        };
        match read {
            Ok(None) => {}
            Ok(Some(pending)) => report.refuse(
                "universe",
                "UNIVERSE_REFRESH_PENDING",
                format!("{}: {pending}", refresh.diff_file.display()),
            ),
            Err(why) => report.refuse(
                "universe",
                "UNIVERSE_DIFF_UNREADABLE",
                format!("{}: {why}", refresh.diff_file.display()),
            ),
        }
    }

    /// `JUDGE_LAG` rows (`latency.rs`): every open `OBSERVING` / `SCENARIO_READY` candidate
    /// whose newest completed `M1` is late at `at_ns` inside its market's regular session —
    /// one row per such bar, with where its minute waits (`lane_cause`).
    fn measure_judge_lags(&mut self, at_ns: i64, report: &mut TickReport) {
        let mut open: BTreeSet<String> = BTreeSet::new();
        let mut late: Vec<(String, String, String, MarketId, Option<i64>, i64)> = Vec::new();
        for record in self.scan.candidates().iter() {
            if !record.is_open()
                || !matches!(
                    record.state(),
                    CandidateState::Observing | CandidateState::ScenarioReady
                )
            {
                continue;
            }
            let candidate = record.id().as_str().to_owned();
            open.insert(candidate.clone());
            let instrument = record.id().instrument_id();
            let Some(&market) = self.markets.get(instrument) else {
                continue;
            };
            let calendar = self.composition.boot.calendar(market);
            let date = local_datetime(at_ns, market_tz(market)).date_naive();
            let Ok(Some(session)) = session_interval(Timeframe::D1, calendar, date) else {
                continue;
            };
            let last_end = self
                .bars
                .latest_completed(instrument, Timeframe::M1)
                .map(|held| held.provenance.occurred_at_ns)
                .filter(|end| *end > session.start_ns);
            let Some(lag) = super::latency::judge_lag_ns(
                at_ns,
                last_end,
                (session.start_ns, session.end_ns),
                MINUTE_NS,
            ) else {
                continue;
            };
            if self.judge_lag_seen.get(&candidate) == Some(&last_end) {
                continue;
            }
            self.judge_lag_seen.insert(candidate.clone(), last_end);
            late.push((
                candidate,
                instrument.to_owned(),
                record.id().strategy_id().to_owned(),
                market,
                last_end,
                lag,
            ));
        }
        self.judge_lag_seen
            .retain(|candidate, _| open.contains(candidate));
        for (candidate, instrument, strategy, market, last_end, lag) in late {
            let cause = match &self.lane_causes {
                Some(sources) => super::lane_cause::explain(sources, market, &instrument, at_ns),
                None => "LANE_CAUSE_SOURCES_NOT_SET".to_owned(),
            };
            report.judge_lags.push(super::latency::JudgeLag {
                candidate,
                instrument,
                strategy,
                last_bar_end_ns: last_end,
                decided_ns: at_ns,
                lag_ms: lag / 1_000_000,
                cause,
            });
        }
    }

    /// `ENTRY_LATENCY` drafts of the entry plans `plans` (`latency.rs`): the decision's instant
    /// from its `CANDIDATE_TRANSITION` (`<candidate>@<decided_ns>`, else `at_ns`), the freshest
    /// intraday bar knowable at it; the commit instant is set once the commit lands.
    fn entry_latency_drafts(
        &self,
        plans: &[ExecutionPlan],
        at_ns: i64,
    ) -> Vec<super::latency::EntryLatency> {
        plans
            .iter()
            .filter_map(|plan| {
                let intent = plan.intents.first()?;
                let instrument = intent.instrument_id().as_str();
                let (candidate, decided_ns) = plan
                    .decision
                    .item(StepKind::CandidateTransition)
                    .and_then(|item| {
                        let (candidate, at) = item.id().rsplit_once('@')?;
                        Some((candidate.to_owned(), at.parse::<i64>().ok()?))
                    })
                    .unwrap_or_else(|| ("PLAN_WITHOUT_CANDIDATE_TRANSITION".to_owned(), at_ns));
                let freshest = [Timeframe::M1, Timeframe::M5, Timeframe::M15]
                    .into_iter()
                    .filter_map(|timeframe| {
                        let held = self.bars.latest_completed(instrument, timeframe)?;
                        (held.provenance.available_at_ns <= decided_ns).then_some((
                            timeframe.code(),
                            held.provenance.occurred_at_ns,
                            held.provenance.available_at_ns,
                        ))
                    })
                    .max_by_key(|(_, _, available)| *available);
                Some(super::latency::EntryLatency {
                    candidate,
                    instrument: instrument.to_owned(),
                    fact_tf: freshest.map(|(timeframe, _, _)| timeframe),
                    bar_end_ns: freshest.map(|(_, end, _)| end),
                    fact_available_ns: freshest.map(|(_, _, available)| available),
                    decided_ns,
                    committed_ns: decided_ns,
                })
            })
            .collect()
    }

    /// `row` with `; lane_cause <placement> <coverage>` appended to its
    /// condition (`lane_cause.rs`) when it is a `DATA_NOT_READY` whose `M1`
    /// lane is not current at the decision — a name the tape has not reached
    /// in a tape market (KR, US since lead 6e 2026-10-14; HOT proximity A-1 7:
    /// its tape slot and age say which), or one the socket does not carry where
    /// the lanes roll from the prints — so its price conditions are `MISSING`;
    /// `row` unchanged otherwise, or when the sources are not set.
    fn with_lane_cause(&self, row: NoTradeRecord) -> NoTradeRecord {
        use stock_runtime::no_trade::{NoTradeReason, NoTradeRecordDraft};
        let Some(sources) = &self.lane_causes else {
            return row;
        };
        let instrument = row.instrument_id().as_str();
        let at = row.decided_at_ns();
        let Some(condition) = row
            .missing_condition()
            .filter(|condition| condition.starts_with("undecidable inputs"))
        else {
            return row;
        };
        let Some(&market) = self.markets.get(instrument) else {
            return row;
        };
        if !row.has_reason(NoTradeReason::DataNotReady) {
            return row;
        }
        // A current M1 (its bar started within the last three minutes) is fed:
        // whatever left the inputs undecidable is not the socket.
        let current = self
            .bars
            .completed(instrument, Timeframe::M1)
            .last()
            .is_some_and(|held| at.saturating_sub(held.bar.ts_ns()) <= 3 * MINUTE_NS);
        if current {
            return row;
        }
        let cause = super::lane_cause::explain(sources, market, instrument, at);
        let draft = NoTradeRecordDraft {
            candidate_id: row.candidate_id().clone(),
            instrument_id: row.instrument_id().clone(),
            decided_at: *row.decided_at(),
            counterfactual: row.counterfactual(),
            reasons: row.reasons().to_vec(),
            evidence_refs: row.evidence_refs().to_vec(),
            data_quality: row.data_quality(),
            strategy_package: row.strategy_package().clone(),
            missing_condition: Some(format!("{condition}; lane_cause {cause}")),
            capital_denial: row.capital_denial().cloned(),
            competing_opportunity: row.competing_opportunity().cloned(),
            order_ref: row.order_ref().map(str::to_owned),
        };
        NoTradeRecord::new(draft).unwrap_or(row)
    }

    /// The daily loss limit from now on, ppm of the account's last close (owner 2026-10-21:
    /// 10 %, [`DAILY_LOSS_LIMIT_PPM`]); 0 turns it off ([`Runner::daily_loss_hold`]).
    pub fn set_daily_loss_limit(&mut self, ppm: i64) {
        self.daily_loss_ppm = ppm.max(0);
    }

    /// The account's daily loss hold (owner 2026-10-21, "하루 손실한도는 전체 시드의 10프로"):
    /// once its value ([`loss_base`] of the ledger's view) is `daily_loss_ppm` or more below
    /// its last session close's marked value (`runtime_nav_point`; the book at cost when the
    /// close was not valued; either with the corrections applied to that close since,
    /// `runtime_nav_restatement`; the broker's close of that session instead when lower,
    /// `account_day`), its automatic new risk stops for the rest of the session — the
    /// reason names the loss it stopped at and the loss now — until a person's resume after the
    /// breach (the desk's 자동매매 ON: `RESUME_NEW_RISK`). Exits never read it. `None` = no
    /// hold: the limit off, a Shadow account, no close yet, or a value that cannot be stated.
    ///
    /// `ledger` is the account's view as the durable ledger states it — before [`paper_cash`]
    /// lowers its free cash to the broker's orderable cash, a sizing figure, not a value.
    fn daily_loss_hold(
        &self,
        host: &HostService,
        account: &Account,
        ledger: &CapitalView,
        now: Time,
    ) -> Result<Option<String>> {
        if self.daily_loss_ppm <= 0 || account.is_shadow() {
            return Ok(None);
        }
        let id = account.key.account_id();
        let today = local_date(account.key.market(), now.unix_ns);
        let Some((nav, book, restated)) = host.nav_close_before(id, &today.to_string())? else {
            return Ok(None);
        };
        let recorded = nav
            .as_deref()
            .and_then(|value| decimal_at_scale(value, ledger.scale))
            .unwrap_or_else(|| i128::from(book))
            .saturating_add(i128::from(restated));
        // The broker is the truth of an account's value (정민님 2026-10-25): the opening is the
        // lower of the runner's close and the broker's close of that session (`account_day`,
        // restated). A close the runner valued above the broker's is no loss to stop at (audit
        // 11-01: US-PAPER-1 10-30 runner 117,619.94 against the broker's 91,211.65 — its cash
        // restated to the broker's after the close, the day read −22 % and held every US entry);
        // where the runner's own value runs below the broker's (KR-PAPER-1 10-30), its close
        // stays the base its present value is measured on.
        let opening = match host.broker_close_before(id, &today.to_string())? {
            Some((total, scale)) if scale == ledger.scale && total > 0 => {
                recorded.min(i128::from(total))
            }
            _ => recorded,
        };
        if opening <= 0 {
            return Ok(None);
        }
        let marks = self.marked_holdings(ledger, now.unix_ns);
        let mut runner_cost: BTreeMap<String, i128> = BTreeMap::new();
        for lot in self.manage.lots() {
            if lot.state().phase().is_terminal() || lot.account().account_id() != ledger.account_id
            {
                continue;
            }
            let cost = lot.state().cost_basis();
            if cost.scale() != ledger.scale {
                return Ok(None);
            }
            *runner_cost
                .entry(lot.state().instrument_id().as_str().to_owned())
                .or_insert(0) += i128::from(cost.raw());
        }
        let Some(base) = loss_base(ledger, &marks, &runner_cost) else {
            return Ok(None);
        };
        let loss = opening.saturating_sub(base);
        let breached = loss > 0
            && loss.saturating_mul(1_000_000)
                >= opening.saturating_mul(i128::from(self.daily_loss_ppm));
        let pct = |raw: i128| raw.max(0).saturating_mul(10_000) / opening.max(1);
        let (since_ns, at_bp) = {
            let mut held = self
                .loss_since
                .lock()
                .map_err(|_| HostError::Contract("the daily loss record is poisoned"))?;
            match held.get(id).filter(|(day, _, _)| *day == today) {
                Some((_, at, bp)) => (*at, *bp),
                None if breached => {
                    held.insert(id.to_owned(), (today, now.unix_ns, pct(loss)));
                    (now.unix_ns, pct(loss))
                }
                None => return Ok(None),
            }
        };
        if let Some((changed, paused)) = host.control_changed_at(id)?
            && changed > since_ns
            && !paused
        {
            return Ok(None);
        }
        let now_bp = pct(loss);
        let at = local_datetime(since_ns, market_tz(account.key.market())).format("%H:%M:%S");
        Ok(Some(format!(
            "{DAILY_LOSS_LIMIT}: {at} 손실 {}.{:02}% ≥ 한도 {}% 로 멈춤 (지금 {}.{:02}%, 전 종가 {} → 지금 {}, 단위 10^-{}) — 자동매매 ON 누르면 재개",
            at_bp / 100,
            at_bp % 100,
            self.daily_loss_ppm / 10_000,
            now_bp / 100,
            now_bp % 100,
            opening,
            base,
            ledger.scale
        )))
    }

    /// Turns the gate preview (`gate_preview.rs`) on — at most once per
    /// `every_ns` of the tick's instant, reading the book through its own
    /// `quotes`, never the decisions' reader — or off (`None`, the default; a
    /// non-positive interval is off too). It never changes a decision: the
    /// local runner turns it on with its observation recorder.
    pub fn set_gate_preview(&mut self, preview: Option<(i64, Box<dyn QuoteSource>)>) {
        self.gate_preview =
            preview
                .filter(|(every_ns, _)| *every_ns > 0)
                .map(|(every_ns, quotes)| GatePreviewState {
                    every_ns,
                    quotes,
                    at_ns: None,
                    last: BTreeMap::new(),
                });
    }

    /// Management, as it stands.
    pub fn manage(&self) -> &ManageRuntime {
        &self.manage
    }

    /// The bar store.
    pub fn bars(&self) -> &BarStore {
        &self.bars
    }

    /// The regime of `market`'s benchmark at `now_ns`
    /// (`forecast_inputs::benchmark_regime`) — `None` when the deployment names no benchmark
    /// for the market or its bars give none. The benchmark is named whatever the packages
    /// derive (`shadow_config.rs`, "Benchmarks"). A KR instrument's §5-3 axes and exit regime
    /// read its board's index ([`Runner::instrument_regime`]).
    pub fn market_regime(&self, market: MarketId, now_ns: i64) -> Option<RegimeReading> {
        let benchmark = self.derivation.as_ref()?.benchmark_of(market)?;
        benchmark_regime(
            &self.bars,
            benchmark,
            self.composition.boot.calendar(market),
            now_ns,
        )
    }

    /// The regime of `instrument`'s index at `now_ns` ([`Runner::regime_index`],
    /// `forecast_inputs.rs` "Boards"): what the KR §5-3 `regime_mult` and `vol_mult` and the
    /// KR exit regime read — the market benchmark's where the deployment names no boards.
    /// `None` when no index is known for it or the index's bars give none.
    pub fn instrument_regime(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Option<RegimeReading> {
        let (index, rule) = self.regime_index(market, instrument, now_ns).ok()?;
        benchmark_regime_on(
            &self.bars,
            &index,
            self.composition.boot.calendar(market),
            now_ns,
            rule,
        )
    }

    /// The index `instrument`'s regime is read on at `now_ns` (SB-56, `forecast_inputs.rs`
    /// "Boards", `derive_regime.rs` "Boards"): its listing board's, as its relative strength's
    /// ([`Runner::rs_index`] — the market benchmark where the deployment names no boards), with
    /// the volatility rule of that index: the absolute cuts only on the market benchmark
    /// (`Board::Kospi`), none on another board's index (`Board::Kosdaq`).
    fn regime_index(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> std::result::Result<
        (String, stock_data::regime::Board),
        stock_features::score_inputs::Missing,
    > {
        let index = self.rs_index(market, instrument, now_ns)?;
        let on_benchmark = self
            .derivation
            .as_ref()
            .and_then(|derivation| derivation.benchmark_of(market))
            .is_some_and(|benchmark| benchmark == index);
        let rule = if on_benchmark {
            stock_data::regime::Board::Kospi
        } else {
            stock_data::regime::Board::Kosdaq
        };
        Ok((index, rule))
    }

    /// Whether `instrument` is a market's benchmark: context, never a
    /// candidate (`derive_acc.rs`, `universe_of`).
    pub fn is_benchmark(&self, instrument: &str) -> bool {
        self.derivation
            .as_ref()
            .is_some_and(|derivation| derivation.is_benchmark(instrument))
    }

    /// The corporate-action price basis the grade reads its lanes on
    /// (`derive_basis.rs`), as last read.
    pub fn price_basis(&self) -> &PriceBasisBook {
        self.grades.price_basis()
    }

    /// Common truth, as it stands — derived facts included
    /// (`RuntimeComposition::view`).
    pub fn truth(&self) -> &RuntimeComposition {
        &self.composition
    }

    /// The daily feeds this boot took from their first fact because the lake
    /// restated their history (module doc, "Boot" step 2), by source name.
    pub fn restated_daily(&self) -> Vec<String> {
        self.restated_daily.keys().cloned().collect()
    }

    /// The last committed tick's number.
    pub const fn tick_seq(&self) -> u64 {
        self.tick_seq
    }

    /// The engine sequence cursor.
    pub const fn issued_seq(&self) -> u64 {
        self.seq
    }

    /// The decision-input producer's position ([`DecisionInputs::checkpoint`]). The runner
    /// keeps none across a restart (module doc, "No journal"): the discovery planner keeps no
    /// position, and a scripted producer a test restarts is handed its own back with
    /// [`DecisionInputs::resume`].
    pub fn decision_checkpoint(&self) -> Option<serde_json::Value> {
        self.inputs.checkpoint()
    }

    /// The next tick runs exits first (a refusal before it).
    pub const fn exits_first(&self) -> bool {
        self.exits_first
    }

    /// The runner's execution mode (`SHADOW`): what its Shadow accounts'
    /// plans are handed off under. A paper account's go out `PAPER`
    /// ([`Runner::accounts`], module doc "Paper accounts").
    pub const fn mode(&self) -> ExecutionMode {
        self.mode
    }

    // ── display valuation (`valuation.rs`) — read by the desk, never by a
    // decision ──────────────────────────────────────────────────────────────

    /// The deployment's instrument → market list (`shadow_config.v1`
    /// `instruments[]`), for the display valuation and a person's entry only
    /// (§9-3): every system decision keeps attributing an instrument by the
    /// views it arrived on.
    pub fn place_instruments(&mut self, markets: BTreeMap<String, MarketId>) {
        self.declared_markets = markets;
    }

    fn display_market(&self, instrument: &str) -> Option<MarketId> {
        self.markets
            .get(instrument)
            .or_else(|| self.declared_markets.get(instrument))
            .copied()
            .or_else(|| self.only_market())
    }

    /// The display valuation at `now` (`valuation.rs`): a mark per tracked
    /// instrument (open candidates, open lots, managed lots) and what it makes
    /// of every lot, scenario, instrument and account. Reads only; the book is
    /// asked at `now`, after every question of the tick. A book that cannot be
    /// read is reported and leaves that instrument its other observations.
    ///
    /// # Errors
    ///
    /// A host read that fails (the capital view, the open lots).
    pub fn valuation(&mut self, host: &HostService, now: Time) -> Result<ValuationSnapshot> {
        let now_ns = now.unix_ns;
        let mut snapshot = ValuationSnapshot {
            published_at_ns: now_ns,
            ..ValuationSnapshot::default()
        };
        // Every open candidate's screen, restated on its SCENARIO document
        // (`candidate_grade`) — the same function the starter asks, at this
        // instant: an S04 candidate's §3-3 grade; another package's screen
        // facts and screeners alone, no grade (it has no grading rule — R1,
        // the desk's candidate detail reads it).
        let graded: Vec<(CandidateId, ScenarioEnvelope)> = self
            .committed
            .values()
            .filter(|record| !record.state.is_terminal())
            .filter_map(|record| Some((record.id.clone(), record.scenario.clone()?)))
            .collect();
        let mut grades: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        for (candidate, scenario) in &graded {
            let hidden_gem = self
                .markets
                .get(candidate.instrument_id())
                .and_then(|market| {
                    self.composition
                        .view(*market, candidate.instrument_id(), 0, now_ns)
                        .ok()
                })
                .as_ref()
                .and_then(decided_grade);
            if let Some(report) = self.candidate_report(candidate, scenario, hidden_gem, now_ns) {
                let doc = if candidate.strategy_id() == S04_STRATEGY_ID {
                    grade_document(&report)
                } else {
                    screen_document(&report)
                };
                grades.insert(candidate.as_str().to_owned(), doc);
            }
        }
        let mut reads = Vec::with_capacity(self.accounts.len());
        for account in &self.accounts {
            reads.push((
                account.key.clone(),
                account.policy.clone(),
                host.capital_view(&account.key, now)?,
                host.open_lots(&account.key)?,
            ));
        }
        let mut tracked: BTreeMap<String, MarketId> = BTreeMap::new();
        for (key, _, _, lots) in &reads {
            for lot in lots {
                tracked.insert(lot.instrument_id.as_str().to_owned(), key.market());
            }
        }
        for lot in self
            .manage
            .lots()
            .filter(|lot| !lot.state().phase().is_terminal())
        {
            tracked
                .entry(lot.state().instrument_id().as_str().to_owned())
                .or_insert(lot.account().market());
        }
        let open: Vec<&CandidateRecordWire> = self
            .committed
            .values()
            .filter(|record| !record.state.is_terminal())
            .collect();
        for record in &open {
            let instrument = record.id.instrument_id();
            if tracked.contains_key(instrument) {
                continue;
            }
            match self.display_market(instrument) {
                Some(market) => {
                    tracked.insert(instrument.to_owned(), market);
                }
                None => snapshot.unplaced.push(instrument.to_owned()),
            }
        }
        snapshot.unplaced.sort();
        snapshot.unplaced.dedup();
        let tolerance = |market: MarketId| {
            reads
                .iter()
                .find(|(key, ..)| key.market() == market)
                .or(reads.first())
                .map(|(_, policy, ..)| policy.quote_max_age_ns)
        };
        let mut marks = BTreeMap::new();
        for (instrument, market) in &tracked {
            let Some(max_age_ns) = tolerance(*market) else {
                continue;
            };
            let mut observations = Vec::with_capacity(3);
            match self.quotes.quote(*market, instrument, now_ns) {
                Ok(Some(quote)) => observations.extend(Observation::book(quote)),
                Ok(None) => {}
                Err(error) => snapshot
                    .refusals
                    .push(format!("{instrument}: book not read: {error}")),
            }
            observations.extend(self.marks.print(instrument));
            if let Some(daily) = self.bars.latest_completed(instrument, Timeframe::D1) {
                observations.extend(Observation::daily(daily.bar, &daily.provenance));
            }
            if let Some(mark) = choose_mark(instrument, *market, &observations, now_ns, max_age_ns)
            {
                marks.insert(instrument.clone(), mark);
            }
        }
        let risk: BTreeMap<&str, stock_domain::numeric::Money> = self
            .manage
            .lots()
            .map(|lot| (lot.position_id(), lot.state().initial_risk_1r()))
            .collect();
        for (key, policy, view, lots) in &reads {
            let mut figures = Vec::with_capacity(lots.len());
            for lot in lots {
                let mark = marks.get(lot.instrument_id.as_str());
                let (row, lot_figures) = lot_row(
                    lot,
                    key.account_id(),
                    key.market(),
                    view.scale,
                    &policy.fees,
                    risk.get(lot.position_id.as_str()).copied(),
                    mark,
                    now_ns,
                );
                snapshot.rows.push(row);
                figures.push((lot_figures, mark.is_some_and(|m| m.stale)));
            }
            let mut row = account_row(view, &figures, now_ns);
            // The planner's capital base as it reads it (lead 46 2026-10-13),
            // for the desk: never derived there from another mark.
            let held = self.marked_holdings(view, now_ns);
            if let Some(doc) = row.doc.as_object_mut() {
                doc.insert("capital_base".into(), capital_base_doc(view, &held, now_ns));
                if let Some(funding) = self.manage.plan_funding_of(key.account_id()) {
                    doc.insert(
                        "plan_reserve".into(),
                        plan_reserve_figures(funding, view.scale),
                    );
                }
            }
            snapshot.rows.push(row);
        }
        for record in &open {
            let instrument = record.id.instrument_id();
            if let (Some(scenario), Some(market)) =
                (record.scenario.as_ref(), tracked.get(instrument))
            {
                let mut row = scenario_row(
                    record.id.as_str(),
                    instrument,
                    *market,
                    scenario,
                    marks.get(instrument),
                    now_ns,
                );
                if let (Some(grade), serde_json::Value::Object(doc)) =
                    (grades.remove(record.id.as_str()), &mut row.doc)
                {
                    doc.insert("candidate_grade".into(), grade);
                }
                snapshot.rows.push(row);
            }
        }
        for (instrument, market) in &tracked {
            let daily: Vec<stock_data::bar::Bar> = self
                .bars
                .completed(instrument, Timeframe::D1)
                .map(|completed| *completed.bar)
                .collect();
            snapshot.rows.push(instrument_row(
                instrument,
                *market,
                &daily,
                marks.get(instrument),
                now_ns,
            ));
        }
        snapshot.marks = marks.into_values().collect();
        Ok(snapshot)
    }

    /// The NAV points due at `now` (`nav_history.rs`): per account, its
    /// market's latest session close while the next session has not opened,
    /// unless a point of that session (or a later one) is on record — the
    /// book at cost from the capital ledger, valued by `valuation`'s account
    /// row. Read by no decision.
    ///
    /// # Errors
    ///
    /// A host read that fails, or a calendar or ledger a point cannot be
    /// built from.
    pub fn nav_points(
        &self,
        host: &HostService,
        now: Time,
        valuation: &ValuationSnapshot,
    ) -> Result<Vec<super::nav_history::NavPoint>> {
        let mut points = Vec::new();
        for account in &self.accounts {
            let calendar = self.composition.boot.calendar(account.key.market());
            let Some((session, closed_at_ns)) =
                super::nav_history::session_close_due(calendar, now.unix_ns)
                    .map_err(HostError::Composition)?
            else {
                continue;
            };
            let previous = host.latest_nav_point(account.key.account_id())?;
            if previous
                .as_ref()
                .is_some_and(|(date, _)| date.as_str() >= session.to_string().as_str())
            {
                continue;
            }
            let view = host.capital_view(&account.key, now)?;
            points.push(
                super::nav_history::nav_point(
                    &view,
                    session,
                    closed_at_ns,
                    now.unix_ns,
                    previous.map_or(0, |(_, cumulative)| cumulative),
                    valuation,
                )
                .map_err(HostError::Composition)?,
            );
        }
        Ok(points)
    }

    /// One pass of the runner's display facts (`runner_facts.rs`,
    /// `runtime.sqlite` generation 17): per market the sector cross-section
    /// the §3-3 grade reads ([`GradeBook::sector_snapshot`], a cache: asking
    /// it changes no decision), each attributed instrument's latest
    /// `STRUCTURE.ZONES` fact in common truth, and the X-1 floors of each
    /// market's newest session as its inputs were set. Nothing it returns is
    /// read back by a decision.
    pub fn runner_facts(&mut self, now_ns: i64) -> super::runner_facts::RunnerFactsPass {
        use super::runner_facts::{RunnerFactsPass, floor_docs, section_publication, zone_doc};
        let mut refusals = Vec::new();
        let floors = floor_docs(&self.held_floors, now_ns, &mut refusals);
        let mut pass = RunnerFactsPass {
            floors,
            refusals,
            ..RunnerFactsPass::default()
        };
        for market in [MarketId::Kr, MarketId::Us] {
            if !self.markets.values().any(|of| *of == market) {
                continue;
            }
            let markets = &self.markets;
            let derivation = self.derivation.as_ref();
            let universe = || -> Vec<&str> {
                markets
                    .iter()
                    .filter(|(id, of)| {
                        **of == market && !derivation.is_some_and(|d| d.is_benchmark(id))
                    })
                    .map(|(id, _)| id.as_str())
                    .collect()
            };
            let benchmark = derivation.and_then(|d| d.benchmark_of(market));
            if let Some(snapshot) = self
                .grades
                .sector_snapshot(&self.bars, market, &universe, benchmark, now_ns)
            {
                pass.sections
                    .push(section_publication(market, &snapshot, now_ns));
            }
        }
        let zones = CapabilityId(super::derive::ZONES.to_owned());
        let confluence = CapabilityId(super::derive::CONFLUENCE.to_owned());
        let benchmark = |id: &str| self.derivation.as_ref().is_some_and(|d| d.is_benchmark(id));
        for (instrument, market) in &self.markets {
            if benchmark(instrument) {
                continue;
            }
            match self.composition.view(*market, instrument, 0, now_ns) {
                Ok(view) => {
                    if let Some(doc) = view
                        .facts
                        .get(&zones)
                        .and_then(|fact| zone_doc(fact, now_ns))
                    {
                        pass.zones.push(doc);
                    }
                    // The bands the runner's factory reads (generation 23, SB-55): the desk's
                    // pattern scenario draws on them.
                    if let Some(fact) = view.facts.get(&confluence) {
                        let quality = view
                            .capabilities
                            .get(&confluence)
                            .map_or(stock_domain::quality::Quality::Missing, |state| {
                                state.quality
                            });
                        pass.confluences
                            .push(super::runner_facts::confluence_doc(fact, quality, now_ns));
                    }
                }
                Err(error) => pass
                    .refusals
                    .push(format!("runner_facts.zones: {instrument}: {error}")),
            }
        }
        pass
    }

    // ── one tick ─────────────────────────────────────────────────────────────

    /// Runs one tick (module doc, "One tick").
    ///
    /// A commit error other than the host's refusal is returned after the scan
    /// and management were restored from the file (module doc, "Refusals");
    /// every other error is returned as it arose, and the next tick starts
    /// from the state the last commit left.
    pub fn tick(
        &mut self,
        host: &mut HostService,
        clock: &mut impl Clock,
        budget: TickBudget,
    ) -> Result<TickReport> {
        self.tick_with_pump(host, clock, budget, &mut |_, _| Ok(None))
    }

    /// [`Runner::tick`] with the execution transport pumped inside it (RUNNER-LOOP-1020 A2):
    /// `pump` takes the frames execd sent — acknowledges them, applies broker truth, answers
    /// pings — at about [`MID_TICK_PUMP_EVERY`] between the derivations of `drain_truth` and the
    /// accounts and candidates of the planner, and returns the instant it last handed the host.
    /// The tick's decision instant never moves (PIT, replay); the host calls after a pump are made
    /// at that pump's instant or later — the host refuses a monotonic step back. 2026-10-20 a
    /// 20–40 s tick left truth queued until it had lapsed and execd stalled on unacknowledged
    /// frames: every paper trigger was refused `TRUTH_LAPSED`.
    /// How often [`Runner::tick_with_pump`] calls its pump ([`MID_TICK_PUMP_EVERY`] unless
    /// set): a test sets zero to pump at every point a tick offers.
    pub fn set_mid_tick_pump_every(&mut self, every: std::time::Duration) {
        self.mid_tick_every = every;
    }

    /// Keeps every card the runner grades, A to D, with its breakdown in the analysis lake's
    /// `card_day` file (정민님 2026-11-03, `card_tape.rs`) — the live serve path's call: a runner
    /// booted for a readiness probe or a deploy rehearsal reads the same deployed lake and keeps
    /// none. Without an analysis lake nothing is kept, said once.
    pub fn keep_card_day(&mut self) {
        self.card_tape.start();
    }

    /// The planning pass's settings (FIX-1021 A3, `runner/resting.rs`): the deploy's
    /// `runner.entry_grades` and `runner.resting`, [`RestingPolicy::default`] until set. The entry
    /// grades are every account's (FIX-1025 C1, `plan::EntryGrades`): the planner admits an entry
    /// of any kind at them, an account admitted later takes them too.
    pub fn set_resting_policy(&mut self, policy: RestingPolicy) {
        for account in &mut self.accounts {
            account.policy.entry_grades = policy.entry_grades.clone();
        }
        self.extended.set_nxt_floor(policy.pre_open.nxt_floor);
        self.resting_policy = policy;
    }

    pub fn tick_with_pump(
        &mut self,
        host: &mut HostService,
        clock: &mut impl Clock,
        budget: TickBudget,
        pump: &mut Pump<'_>,
    ) -> Result<TickReport> {
        if budget.inputs == 0 || budget.inputs > self.queue_capacity {
            return Err(HostError::Contract(
                "a tick applies 1..=queue_capacity inputs",
            ));
        }
        if self.resync_due {
            self.resync(host)?;
        }
        let now = clock.sample()?;
        let at = decision_pit(now.unix_ns)?;
        let exits_first = self.exits_first;
        let mut report = TickReport::new(now, exits_first);
        let mut stage_from = now.monotonic_ns;
        // The same stages on the wall clock (`wall.<stage>`): the runner's clock is scripted in a
        // replay, where the stages above read 0 (2026-10-20).
        let mut wall = std::time::Instant::now();
        let tick_seq = self
            .tick_seq
            .checked_add(1)
            .ok_or(HostError::Contract("tick numbers are exhausted"))?;
        // The session closes this tick's inputs apply (FIX-1025 B10: closed lots go at one).
        let closes_before = self.closes.clone();

        // ① ② ③ inputs, drain — the derivations included.
        self.probe_daily(now, &mut report);
        wall_mark(&mut wall, &mut report, "wall.tick.inputs.probe_daily");
        self.seed_intraday_due(now, false)?;
        wall_mark(&mut wall, &mut report, "wall.tick.inputs.seed");
        self.refresh_tails(now, &mut report);
        wall_mark(&mut wall, &mut report, "wall.tick.inputs.tails");
        let applied = self.drain_inputs(now, budget, &mut report)?;
        wall_mark(&mut wall, &mut report, "wall.tick.inputs.drain");
        // A seed's queued facts drain with the tick's own (`seed_intraday_due`).
        let drained = !applied.is_empty() || std::mem::take(&mut self.intraday_drain_due);
        // The host's instant: the tick's until a pump hands the host a later one.
        let mut host_now = now;
        let mut views = if drained {
            let truth = {
                let mut mid = MidTick::new(pump, host, clock, host_now, self.mid_tick_every);
                let truth =
                    self.drain_truth(truth_time(now), &mut report.refusals, &mut || mid.pump())?;
                host_now = mid.host_now;
                truth
            };
            report.bar_refusals += truth.bar_refusals;
            report.derived = truth.derived;
            for (name, ns) in [
                ("wall.tick.inputs.truth.drain", truth.spent_ns[0]),
                ("wall.tick.inputs.truth.observe", truth.spent_ns[1]),
                ("wall.tick.inputs.truth.derive", truth.spent_ns[2]),
                ("wall.tick.inputs.truth.publish", truth.spent_ns[3]),
                (
                    "wall.tick.inputs.truth.rounds_x1e6",
                    truth.rounds as u128 * 1_000_000,
                ),
            ] {
                report
                    .stage_ns
                    .push((name, u64::try_from(ns).unwrap_or(u64::MAX)));
            }
            truth.views
        } else {
            Vec::new()
        };
        wall_mark(&mut wall, &mut report, "wall.tick.inputs.truth");
        if drained {
            let refreshed =
                self.refresh_daily_inputs(&applied, &views, truth_time(now), &mut report.refusals)?;
            report.bar_refusals += refreshed.bar_refusals;
            report.derived += refreshed.derived;
            views.extend(refreshed.views);
        }
        wall_mark(&mut wall, &mut report, "wall.tick.inputs.refresh_daily");
        report.inputs = applied.len();
        report.applied = applied
            .into_iter()
            .map(|taken| (taken.source, taken.index, taken.input))
            .collect();
        report.views = views.len();
        let catching_up = self.catching_up()?;
        report.catching_up = catching_up;
        let inputs_ended = stage_mark(clock, &mut stage_from, &mut report, "tick.inputs")?;
        wall_mark(&mut wall, &mut report, "wall.tick.inputs");
        // The tick takes decisions: not exits first, not catching up.
        let decides = !exits_first && !catching_up;
        let mut gathered = Gathered::default();
        // The scenario follow-up (module doc): what this tick owed, and what
        // it leaves owed to the next deciding tick.
        let mut due_followups: BTreeSet<String> = BTreeSet::new();
        let mut turned_observing: BTreeSet<String> = BTreeSet::new();

        // §9-5 g4l (8th audit I1-A): the live link's room, which every management call of the
        // tick takes its live frames from — sells, adds and cancels (audit #3 MED-3) — so no
        // live frame past it refuses the tick, the Shadow and paper exits with it. Stated again
        // where a frame management did not send was gathered (`state_live_room`).
        self.state_live_room(host, &gathered)?;

        // ④ one read of every account, and the execution events.
        let mut accounts_spent = AccountsSpent::default();
        let mut reads = self.read_accounts(
            host,
            now,
            reads_instant(now, inputs_ended),
            &mut accounts_spent,
        )?;
        self.state_plan_funding(&reads, now);
        for read in &reads {
            if let Err(why) = &read.new_risk {
                report
                    .account_not_ready
                    .insert(read.key.account_id().to_owned(), why.clone());
            }
        }
        let events_mono = clock.sample()?.monotonic_ns;
        if let Some(ns) = elapsed(stage_from, events_mono) {
            report.stage_ns.push(("tick.accounts", ns));
        }
        stage_from = events_mono;
        // 정민님 2026-11-03: the broker's holdings, for an answer about a lot's own order its
        // books cannot state to be taken at (the execution events below and the stuck lots).
        self.state_broker_positions(&reads, now.unix_ns);
        let (execution_cursor, filled) = self.execution(host, at, &mut gathered, &mut report)?;
        let execution_ended = stage_mark(clock, &mut stage_from, &mut report, "tick.execution")?;
        wall_mark(&mut wall, &mut report, "wall.tick.execution");

        // ④¼ a human protective handoff whose own TTL has passed stops holding its lot
        // (`HostService::expire_protect_handoffs`) — after the execution events, so a fill
        // that carried one out resolves it first, and before the capital actions an
        // unresolved one refuses. A refusal is reported and the tick goes on: its commit
        // judges the writer.
        if let Err(error) = host.expire_protect_handoffs(now) {
            report.refuse("protect_handoffs", "PROTECT_EXPIRY_NOT_WRITTEN", &error);
        }

        // ④½ the capital actions of the held lots (LIVE-12), before any price of the
        // tick is judged against a stop; a lot book that moved is read again, so the
        // gates see the shares the lots now hold.
        self.state_live_room(host, &gathered)?;
        if self.corporate_actions(host, &reads, at, &mut gathered, &mut report) {
            reads = self.read_accounts(
                host,
                now,
                reads_instant(now, execution_ended),
                &mut accounts_spent,
            )?;
            self.state_plan_funding(&reads, now);
        }
        let actions_ended = stage_mark(
            clock,
            &mut stage_from,
            &mut report,
            "tick.corporate_actions",
        )?;

        // ④¾ FIX-1025 A10: the broker's holdings are the lots' books, the reducer's and the
        // ledger's, before any price is judged against them; a ledger that moved is read again.
        if self.broker_restatements(host, &reads, at, &mut gathered, &mut report) {
            reads = self.read_accounts(
                host,
                now,
                reads_instant(now, actions_ended),
                &mut accounts_spent,
            )?;
            self.state_plan_funding(&reads, now);
        }
        stage_mark(
            clock,
            &mut stage_from,
            &mut report,
            "tick.broker_restatements",
        )?;

        report.stage_ns.extend(accounts_spent.stages());

        // ⑤ management of the lots already open, before any new risk — a lot whose entry froze
        // no daily ATR takes the one of the sessions before its entry first (OVERHAUL-1103 item
        // 1, `runner/entry_atr.rs`), so this tick's extended observation judges its breach.
        self.fill_entry_atrs(at, &mut gathered, &mut report)?;
        self.state_live_room(host, &gathered)?;
        self.manage_step(host, &views, &reads, at, &mut gathered, &mut report)?;
        stage_mark(clock, &mut stage_from, &mut report, "tick.manage")?;
        wall_mark(&mut wall, &mut report, "wall.tick.manage");

        // ⑥ decision inputs and the scan — the boot's views with the tick's
        // own at the first tick that decides (module doc, "Boot" step 6);
        // nothing while a restated daily feed still catches up.
        let mut decisions = None;
        let mut drafts = Vec::new();
        if catching_up {
            self.withheld
                .extend(views.iter().map(|view| view.instrument.clone()));
        } else if !exits_first {
            // OVERHAUL-1103 O-21: an unfilled candidate whose price basis moved since its
            // scenario closes before the scan or the planning pass could order on its old numbers
            // (`runner/basis_moved.rs`).
            self.close_basis_moved(at, &mut gathered, &mut drafts, &mut report)?;
            let boot_views = if self.boot_views_due {
                self.boot_views(&views, now.unix_ns)?
            } else {
                Vec::new()
            };
            report.boot_views = boot_views.len();
            let decided: std::borrow::Cow<'_, [TruthView]> = if boot_views.is_empty() {
                std::borrow::Cow::Borrowed(views.as_slice())
            } else {
                let mut all = views.clone();
                all.extend(boot_views);
                std::borrow::Cow::Owned(all)
            };
            // The scenario follow-up (module doc): the discovery planner also
            // reads the instruments owed one, the scan does not.
            if self.boot_views_due {
                let observing = self.observing_instruments(None);
                self.followups.extend(observing);
            }
            due_followups = std::mem::take(&mut self.followups);
            let followup_views = self.followup_views(&due_followups, &decided, now.unix_ns)?;
            report.followup_views = followup_views.len();
            let planned: std::borrow::Cow<'_, [TruthView]> = if followup_views.is_empty() {
                std::borrow::Cow::Borrowed(decided.as_ref())
            } else {
                let mut all = decided.to_vec();
                all.extend(followup_views);
                std::borrow::Cow::Owned(all)
            };
            let injected = self.decision_inputs(&planned, at, &mut report)?;
            self.note_setups_quality(&planned, &mut report);
            decisions = Some(InjectedWire::of(&injected));
            self.apply_injected(injected, at, &mut gathered, &mut drafts, &mut report);
            stage_mark(clock, &mut stage_from, &mut report, "tick.decision_inputs")?;
            wall_mark(&mut wall, &mut report, "wall.tick.decision_inputs");
            match self.scan.on_timer(at, self.seq) {
                Ok(outputs) => self.scan_outputs(
                    outputs,
                    at.decision_at_ns(),
                    &mut gathered,
                    &mut drafts,
                    &mut report,
                ),
                Err(error) => report.refuse("scan.on_timer", error.code(), &error),
            }
            // FLOW-1018 §1-3: what the candidates' previews read of the views — noted before the
            // scan, so the grade floor reads this tick's facts.
            self.note_list_views(&decided);
            self.park_below_grade_floor(at.decision_at_ns(), &mut report);
            let mut seq = self.seq;
            match self.scan.on_views(&decided, &self.bars, &mut seq, at) {
                Ok(outputs) => {
                    self.seq = seq;
                    self.scan_outputs(
                        outputs,
                        at.decision_at_ns(),
                        &mut gathered,
                        &mut drafts,
                        &mut report,
                    );
                }
                Err(error) => report.refuse("scan.on_views", error.code(), &error),
            }
            // Owed at the next deciding tick: the instruments whose
            // candidates turned `OBSERVING` now.
            turned_observing = self.observing_instruments(Some(at.decision_at_ns()));
            self.measure_judge_lags(at.decision_at_ns(), &mut report);
            stage_mark(clock, &mut stage_from, &mut report, "tick.scan")?;
            wall_mark(&mut wall, &mut report, "wall.tick.scan");
            if !views.is_empty() {
                report
                    .reaction_ns
                    .extend(elapsed(now.monotonic_ns, clock.sample()?.monotonic_ns));
            }
        }

        // The parts of `tick.plan`, each its own stage (`tick.plan.*`, a wall-clock span beside
        // the stage marks, never the runner's clock): 2026-10-20 `tick.plan` alone held the loop
        // 20–36 s once ~200 candidates waited, and the stage did not say which part.
        let mut part = std::time::Instant::now();
        let mut plan_part = |report: &mut TickReport, name: &'static str| {
            report.stage_ns.push((
                name,
                u64::try_from(part.elapsed().as_nanos()).unwrap_or(u64::MAX),
            ));
            part = std::time::Instant::now();
        };
        // FIX-1021 A3: the planning pass — the resting limits placed ahead in the market's entry
        // window, each judged once a session and revision per account (`runner/resting.rs`). A
        // draft's instrument that brought no view this tick (the pre-open) is planned on the view
        // common truth states of it now.
        // OVERHAUL-1103 O-17: the open lots' earnings ahead, stated (no sell logic reads it).
        if decides {
            report.lot_earnings = self.lot_earnings(at.decision_at_ns());
        }
        if decides {
            let placed = self.resting_pass(&reads, at, &mut drafts, &mut report);
            for draft in &drafts[drafts.len() - placed..] {
                let instrument = draft.candidate_id.instrument_id();
                if views.iter().any(|view| view.instrument == instrument) {
                    continue;
                }
                if let Some(&market) = self.markets.get(instrument) {
                    views.push(
                        self.composition
                            .view(market, instrument, 0, now.unix_ns)
                            .map_err(composition)?,
                    );
                }
            }
        }
        plan_part(&mut report, "tick.plan.resting");
        // The triggers held for fresh broker truth are judged again, as they
        // were drafted (lead 46 2026-10-13).
        if decides {
            self.reinject_truth_holds(&mut drafts);
        }

        // The candidates as the scan left them, before any account's planning
        // moved one: what a paper account's planner judges its drafts and
        // starters against, so the Shadow account's answer to a trigger
        // (ordered, released) never decides whether a paper account sees it. Shared, not copied:
        // the scan's first move after it copies the registry (`ScanRuntime::shared_candidates`).
        let triggered = (decides
            && self
                .accounts
                .iter()
                .any(|account| !self.is_primary_account(account.key.account_id())))
        .then(|| self.scan.shared_candidates());
        plan_part(&mut report, "tick.plan.holds_clone");

        // ⑥½ starter lots (`STRATEGY.md` §5-2): a scenario that ended takes its
        // plan with it, and a trigger of a candidate with an open starter lot
        // is that lot's main entry — of that account's lot — not a new lot.
        let mut mains = BTreeSet::new();
        if decides {
            self.state_live_room(host, &gathered)?;
            mains = self.starter_lots(host, &reads, &drafts, at, &mut gathered, &mut report)?;
        }
        plan_part(&mut report, "tick.plan.starter_lots");

        // ⑥¾ a person's orders (§9-3): placed before the planner's entries, which then plan in
        // the cash, the daily room and the frames they left; every one resolved in this commit.
        // First the playbook zones the views stated (X3): what a NEW_ENTRY is evaluated against,
        // and what it is placed on here.
        host.state_playbook_bands(std::mem::take(&mut self.band_statements));
        self.human_orders(
            host,
            &reads,
            &views,
            at,
            decides,
            &mut gathered,
            &mut report,
        )?;
        plan_part(&mut report, "tick.plan.human");

        // ⑦ one planner batch per account, in the room the exits left — the
        // triggers, then the starters of the candidates still waiting.
        if decides || !drafts.is_empty() {
            let rooms = self.rooms(host, &gathered)?;
            let mut mid = MidTick::new(pump, host, clock, host_now, self.mid_tick_every);
            self.plan_entries(
                &Entries {
                    drafts: &drafts,
                    mains: &mains,
                    triggered: triggered.as_deref(),
                },
                &views,
                &reads,
                rooms,
                at,
                &mut gathered,
                &mut report,
                &mut || mid.pump(),
            )?;
            host_now = mid.host_now;
        }
        // No reader is left: a later move of the tick copies nothing.
        drop(triggered);
        // `WAVE2_CONTRACT` §6 at every deciding tick: a trigger the planning left neither
        // ordered, released nor held goes back to `WATCH` (11-02, `release_stranded_triggers`).
        if decides {
            self.release_stranded_triggers(at, &mut report);
        }
        plan_part(&mut report, "tick.plan.entries");

        stage_mark(clock, &mut stage_from, &mut report, "tick.plan")?;

        wall_mark(&mut wall, &mut report, "wall.tick.plan");
        // The gate preview's accounts, before the commit takes the tick's
        // plans (`gate_preview.rs`).
        let preview = (decides && self.gate_preview_due(now.unix_ns))
            .then(|| preview_accounts(&reads, &gathered));

        // ⑧ one commit — of what the tick changed, never a journal of its inputs (FIX-1025 B3:
        // `runner_journal` is gone in generation 29, and a source cursor moving alone is no reason
        // to commit). Inputs applied alone commit nothing either: the market's state is the
        // lake's, rebuilt at a boot (module doc, "Boot"). The execution cursor moving is a reason:
        // it is where a restart reads `execution_events` on from (`runner_cursor`).
        // No-trade rows are no longer stored (generation 29): the tick reports them.
        report.no_trades = gathered.no_trades.len();
        report.no_trade_rows = std::mem::take(&mut gathered.no_trades);
        // FIX-1025 D8: the commit's parts on the wall clock (`TickReport::stage_ns`).
        let mut commit_from = std::time::Instant::now();
        let (candidates, positions) = self.rows(&gathered)?;
        wall_mark(&mut commit_from, &mut report, "tick.commit.rows");
        // The judgment layer's display of the held lots whose statement changed (design §14-2),
        // in the tick's own commit.
        let judge_view = self.judge_view_changes(at.decision_at_ns(), &mut report);
        wall_mark(&mut commit_from, &mut report, "tick.commit.judge_view");
        gathered.judge_view.clone_from(&judge_view);
        // FIX-1025 B4/B10 (`lot_notes.rs`): the tick's lot notes, each broker account's session
        // row once its session closed, and the closed lots that go at a close this tick.
        let closing: Vec<MarketId> = self
            .closes
            .iter()
            .filter(|(market, close)| closes_before.get(*market) != Some(*close))
            .filter_map(|(market, _)| MarketId::from_code(market).ok())
            .collect();
        let pruned = self.notes.prunable(&closing);
        // FIX-1025 E9: the §2 gate's verdicts of this tick on names that are no candidate.
        self.note_gate_names(&report);
        let lot_notes = self.notes.notes(&gathered.lot_notes);
        let tick_notes = std::mem::take(&mut gathered.lot_notes);
        let account_days = self.account_days(host, now, &mut report);
        let needed = !lot_notes.is_empty()
            || !account_days.is_empty()
            || !pruned.is_empty()
            || self.seq != self.committed_seq
            || execution_cursor != self.execution_cursor
            || !candidates.is_empty()
            || !positions.is_empty()
            || !gathered.holds.is_empty()
            || !gathered.families.is_empty()
            || !gathered.allocations.is_empty()
            || !gathered.exits.is_empty()
            || !gathered.entries.is_empty()
            || !gathered.cancels.is_empty()
            || !gathered.human.is_empty()
            || !gathered.human_waits.is_empty()
            || !judge_view.is_empty()
            || !gathered.alerts.is_empty()
            || self.day_book.is_pending();
        if needed {
            let (exits, entries) = (gathered.exits.len(), gathered.entries.len());
            let latencies = self.entry_latency_drafts(&gathered.entries, now.unix_ns);
            let alerts = std::mem::take(&mut gathered.alerts);
            let mut commit = self.commit_of(
                tick_seq,
                (candidates.clone(), positions.clone()),
                execution_cursor,
                &mut gathered,
            );
            commit.day = self.day_book.pending();
            commit.day.lot_notes = lot_notes;
            commit.day.account_days = account_days.clone();
            commit.day.pruned = pruned.clone();
            commit.day.alerts.extend(alerts);
            // FIX-1025 E10: at a market's close the alert window's oldest rows go.
            commit.day.prune_before_ns = (!closing.is_empty()).then(|| {
                now.unix_ns
                    .saturating_sub(stock_domain::sqlite::day_records::ALERT_KEEP_NS)
            });
            // The digest is the decision's: the preview's verdicts are display (TickReport).
            let gates = std::mem::take(&mut commit.day.gates);
            report.commit_digest = Some(digest(&serde_json::to_vec(&commit)?));
            commit.day.gates = gates;
            report.cancels = commit.cancels.len();
            report.commit_rows = [
                ("candidates", commit.candidates.len()),
                ("positions", commit.positions.len()),
                ("plans", commit.plans.len()),
                ("cancels", commit.cancels.len()),
                ("families", commit.families.len()),
                ("allocations", commit.allocations.len()),
                ("holds", commit.holds.len()),
                ("human", commit.human.len()),
                ("human_waits", commit.human_waits.len()),
                ("judge_view", commit.judge_view.len()),
                ("day_candidates", commit.day.candidates.len()),
                ("day_dropped", commit.day.dropped.len()),
                ("day_names", commit.day.names.len()),
                ("lot_notes", commit.day.lot_notes.len()),
                ("account_days", commit.day.account_days.len()),
                ("pruned", commit.day.pruned.len()),
                ("day_gates", commit.day.gates.len()),
                ("gate_names", commit.day.gate_names.len()),
                ("alerts", commit.day.alerts.len()),
            ]
            .into_iter()
            .filter(|(_, rows)| *rows > 0)
            .collect();
            wall_mark(&mut commit_from, &mut report, "tick.commit.digest");
            // Each plan is handed off in its account's mode: a paper account's
            // `PAPER`, every other the runner's (module doc, "Paper accounts").
            let committed = if self.accounts.iter().all(Account::is_shadow) {
                host.commit_tick(commit, self.mode, host_now, CrashPoint::None)
            } else {
                host.commit_tick_with_modes(
                    commit,
                    self.mode,
                    &self.account_modes(),
                    host_now,
                    CrashPoint::None,
                )
            };
            wall_mark(&mut commit_from, &mut report, "tick.commit.write");
            match committed {
                Ok(receipt) => {
                    let committed_mono = clock.sample()?.monotonic_ns;
                    self.committed(tick_seq, &receipt, &candidates, &positions);
                    self.judge_view_committed(judge_view);
                    self.day_book.committed();
                    // FIX-1025 B10: a closed lot whose row the commit deleted leaves the runtime.
                    let forgotten = self.manage.forget_closed(&pruned);
                    self.notes.committed(&tick_notes, &account_days, &forgotten);
                    self.execution_cursor = execution_cursor;
                    if decides {
                        self.pending = None;
                    }
                    self.exits_first = false;
                    let decided = gathered.planned_lots.intersection(&filled).count();
                    if let Some(sample) = elapsed(events_mono, committed_mono) {
                        report
                            .position_ns
                            .extend(std::iter::repeat_n(sample, decided));
                    }
                    report.exits = exits;
                    report.entries = entries;
                    let committed_ns = now
                        .unix_ns
                        .saturating_add(committed_mono.saturating_sub(now.monotonic_ns));
                    report.entry_latencies = latencies
                        .into_iter()
                        .map(|draft| super::latency::EntryLatency {
                            committed_ns,
                            ..draft
                        })
                        .collect();
                    report.tick_seq = Some(tick_seq);
                    report.receipt = Some(receipt);
                    wall_mark(&mut commit_from, &mut report, "tick.commit.after");
                }
                Err(error) => {
                    self.defer(decisions, !decides);
                    let restored = self.resync(host);
                    match error {
                        HostError::Contract(reason) => {
                            restored?;
                            report.refused = Some(reason);
                        }
                        error => return Err(error),
                    }
                }
            }
        }
        // The boot's views were decided on and nothing refused what they
        // decided: a refused commit restored the scan, so they are due again.
        if decides && report.refused.is_none() {
            self.boot_views_due = false;
            self.withheld.clear();
        }
        // A refused commit restored the scan: what this tick owed is owed
        // again (the candidates it turned `OBSERVING` were restored away, and
        // a view of their instruments decides their discovery again).
        if report.refused.is_some() {
            self.followups.extend(due_followups);
        }
        self.followups.extend(turned_observing);

        report.liquidity_floors = std::mem::take(&mut self.floors_set);
        report.x1_floors = std::mem::take(&mut self.x1_set);
        report.session_inputs = std::mem::take(&mut self.inputs_set);
        report.regular_sessions = std::mem::take(&mut self.regular_read);
        // SB-40 (c): the lane faults since the last tick, the boot's included.
        let (faults, dropped) = self.composition.take_lane_faults();
        report.lane_faults = lane_fault_notes(faults);
        report.lane_faults_dropped = dropped;
        // G2 strategy audit M11: the junk filter's day census and the health it moved.
        let judged = std::mem::take(&mut report.junk_judged);
        report.junk_health = self.fold_junk_census(judged);
        self.note_junk_census(&report.junk_health, at.decision_at_ns());
        // 정민님 2026-11-03: the graded cards to the `card_day` file — after the commit, on the
        // tape's own thread (`card_tape.rs`).
        self.card_tape.flush_due(now.unix_ns);
        stage_mark(clock, &mut stage_from, &mut report, "tick.commit")?;
        wall_mark(&mut wall, &mut report, "wall.tick.commit");
        // ⑧½ the gate preview (`gate_preview.rs`): after the commit, which
        // cannot see it; a refused commit restored the scan — none then.
        if let Some(accounts) = preview
            && report.refused.is_none()
        {
            let previews = self.preview_gates(&views, &accounts, at);
            // FIX-1025 E9: each verdict that moved goes on its candidate's day row.
            self.note_gate_previews(&previews);
            report.gate_preview = Some(previews);
            stage_mark(clock, &mut stage_from, &mut report, "tick.preview")?;
            wall_mark(&mut wall, &mut report, "wall.tick.preview");
        }
        Ok(report)
    }

    /// Reopens every daily feed whose partition holds a newer generation, or
    /// whose month has turned to one that holds a generation ([`DailyFeed`]),
    /// at most once per [`DAILY_PROBE_NS`] of the engine clock. A feed that
    /// cannot be probed or reopened keeps its bytes and is reported; it is
    /// probed again at the next round.
    /// Seeds a market's intraday lanes from the lake's minute history
    /// (`lake_intraday.rs`) once per market-local date: at the boot, and then
    /// [`INTRADAY_SEED_LEAD_NS`] before the market's own regular open — KR
    /// before 09:00 KST, US before 09:30 ET — so the previous session the
    /// minute ingest committed after its close is in (대표님 2026-10-05: each
    /// market before its own open, not on another market's clock). A day the
    /// calendar closes is not seeded. A seed that fails is logged and the tick
    /// goes on: the lane then stays as the tape leaves it and the scan's gate
    /// reports it `MISSING`, never a filled bar.
    fn seed_intraday_due(&mut self, now: Time, boot: bool) -> Result<()> {
        for index in 0..self.intraday_seeds.len() {
            let market = self.intraday_seeds[index].market;
            let today = local_date(market, now.unix_ns);
            let last = self.intraday_seeded.get(market.code()).copied();
            let open_ns = if boot {
                None
            } else {
                session_on(self.composition.boot.calendar(market), today)?
                    .map(|session| session.open_ns)
            };
            if !intraday_seed_due(last, today, boot, open_ns, now.unix_ns) {
                continue;
            }
            match lake_intraday::seed_intraday_lanes(
                &mut self.composition,
                &mut self.bars,
                &self.intraday_seeds[index],
                truth_time(now),
            ) {
                Ok(report) => {
                    eprintln!("{}", report.to_json(market));
                    self.intraday_drain_due |= report.truth_queued > 0;
                }
                Err(error) => eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "INTRADAY_SEED_FAILED",
                        "market": market.code(),
                        "error": error.to_string(),
                    })
                ),
            }
            self.intraday_seeded
                .insert(market.code().to_string(), today);
        }
        Ok(())
    }

    /// FLOW-1018 §1-1 (T1.1, lead 10-18): the instruments of `instruments` a junk rule holds for
    /// at `at_ns` (`junk_filter::judge_at` on `market`'s latest completed session), with the
    /// first holding rule and the detail — the planner's `PlanMarket::junk` (`g12j`: no entry,
    /// whatever the grade). A filter not judged, or no completed session, holds nothing.
    fn junk_holds<'a>(
        &self,
        market: MarketId,
        instruments: impl Iterator<Item = &'a str>,
        at_ns: i64,
    ) -> BTreeMap<String, super::plan::JunkHold> {
        let calendar = self.composition.boot.calendar(market);
        let Some(session) = completed_session(calendar, at_ns) else {
            return BTreeMap::new();
        };
        instruments
            .filter_map(|instrument| {
                junk_filter::judge_at(
                    &self.lake_inputs,
                    market,
                    instrument,
                    (session, calendar),
                    at_ns,
                )
                .exclusion()
                .map(|(rule, detail)| {
                    (
                        instrument.to_owned(),
                        super::plan::JunkHold { rule, detail },
                    )
                })
            })
            .collect()
    }

    /// FLOW-1018 §1-5 ② (T1.1): `instrument`'s F4 quality gate at `at_ns`
    /// (`stock_analysis::scan_setups::f4_quality`) — the junk filter on the latest completed
    /// session (`junk_filter::judge_at`: passed = its run read, a rule judged and none holding)
    /// and the cash quality of the story run (`q_cash_quality`) of that session or the one
    /// before (the junk filter's run rule, the same statements); `None` = not stated.
    fn f4_quality(&self, market: MarketId, instrument: &str, at_ns: i64) -> Option<bool> {
        let calendar = self.composition.boot.calendar(market);
        let session = completed_session(calendar, at_ns)?;
        let junk = junk_filter::judge_at(
            &self.lake_inputs,
            market,
            instrument,
            (session, calendar),
            at_ns,
        )
        .passed();
        let oldest = super::liquidity_floor::previous_session(calendar, session).unwrap_or(session);
        let cash = self
            .lake_inputs
            .story_run(market, instrument, at_ns)
            .ok()
            .filter(|run| run.session >= oldest)
            .and_then(|run| match run.columns.get("q_cash_quality") {
                Some(Ok(1.0)) => Some(true),
                Some(Ok(0.0)) => Some(false),
                _ => None,
            });
        stock_analysis::scan_setups::f4_quality(junk, cash)
    }

    fn probe_daily(&mut self, now: Time, report: &mut TickReport) {
        if self
            .daily_probed_ns
            .is_some_and(|at| now.monotonic_ns.saturating_sub(at) < DAILY_PROBE_NS)
        {
            return;
        }
        self.daily_probed_ns = Some(now.monotonic_ns);
        // The probe's parts on the wall clock (`wall.tick.inputs.probe_daily.*`, DESK-1101 P3-1:
        // ~0.6 s a minute with every market closed, and nothing said which part).
        let mut part = std::time::Instant::now();
        if let Some(derivation) = self.derivation.as_mut()
            && let Err(error) = derivation.refresh_acc_inputs(now.unix_ns)
        {
            report.refuse("acc_inputs", "ACC_INPUTS_NOT_READ", error);
        }
        // Reads only the partitions whose generation moved
        // (`RegularSessionValueBook::refresh`).
        if let Some(derivation) = self.derivation.as_mut()
            && let Err(error) = derivation.refresh_regular_session_values()
        {
            report.refuse(
                "regular_session_values",
                "REGULAR_SESSION_VALUES_NOT_READ",
                error,
            );
        }
        // Reads only the partitions whose generation moved (`VolumeProfileBook::refresh`).
        if let Some(derivation) = self.derivation.as_mut()
            && let Err(error) = derivation.refresh_volume_profiles()
        {
            report.refuse("volume_profiles", "VOLUME_PROFILES_NOT_READ", error);
        }
        wall_mark(&mut part, report, "wall.tick.inputs.probe_daily.books");
        let markets = self.markets_traded();
        if let Err(error) = self.grades.references_mut().refresh(&markets, now.unix_ns) {
            report.refuse("instrument_reference", "REFERENCE_NOT_READ", error);
        }
        if let Err(error) = self.lake_inputs.refresh(&markets, now.unix_ns) {
            report.refuse("lake_inputs", "LAKE_INPUTS_NOT_READ", error);
        }
        // The KR investor flows (`kr_flow.rs`, SB-64): the last completed sessions' window,
        // read again only when its partitions moved (and once an admission grace after).
        if markets.contains(&MarketId::Kr) {
            let sessions = completed_sessions(
                self.composition.boot.calendar(MarketId::Kr),
                MarketId::Kr,
                now.unix_ns,
                super::kr_flow::FLOW_READ_SESSIONS,
            );
            if !sessions.is_empty()
                && let Err(error) = self.kr_flow.refresh(&sessions, now.unix_ns)
            {
                report.refuse("kr_flow", "KR_FLOW_NOT_READ", error);
            }
        }
        wall_mark(
            &mut part,
            report,
            "wall.tick.inputs.probe_daily.lake_inputs",
        );
        // The anchored VWAPs' disclosure anchors (`derive.rs`, "Confluence"), read after the
        // lake inputs: KR from the DART poll and the admissible snapshot's list, US from the
        // SEC 8-Ks (SB-54).
        if let Some(derivation) = self.derivation.as_ref() {
            let book = Some(derivation.acc_inputs());
            let mut anchors: Vec<(String, Vec<i64>)> = Vec::new();
            for market in [MarketId::Kr, MarketId::Us] {
                for id in derivation.instrument_ids(market) {
                    let (polled, sec) = match market {
                        MarketId::Kr => (self.polled_of(market, &id, now.unix_ns), Vec::new()),
                        MarketId::Us => {
                            (Vec::new(), self.lake_inputs.sec_filings(&id, now.unix_ns))
                        }
                    };
                    if let Some(list) = disclosure::event_anchor_instants(
                        book,
                        &polled,
                        &sec,
                        market,
                        &id,
                        now.unix_ns,
                    ) {
                        anchors.push((id, list));
                    }
                }
            }
            if let Some(derivation) = self.derivation.as_mut() {
                for (id, list) in anchors {
                    derivation.set_event_anchors(&id, list);
                }
                derivation.set_event_source(MarketId::Kr, None);
                derivation.set_event_source(MarketId::Us, None);
            }
        }
        wall_mark(&mut part, report, "wall.tick.inputs.probe_daily.anchors");
        // FLOW-1018 §1-5: F4's adverse filings for the setups judge, over the disclosure source
        // the gate reads (KR the admissible snapshot's list and the poll, the US the 8-Ks over the
        // filer's SEC fetch receipts).
        if let Some(derivation) = self.derivation.as_ref() {
            let book = Some(derivation.acc_inputs());
            let mut adverse = Vec::new();
            for market in [MarketId::Kr, MarketId::Us] {
                for id in derivation.instrument_ids(market) {
                    let source = disclosure::disclosure_source(
                        book,
                        self.polled_of(market, &id, now.unix_ns),
                        &self.receipts_of(market, &id, now.unix_ns),
                        market,
                        &id,
                        now.unix_ns,
                    );
                    let days = stock_features::disclosure_readings::adverse_reduce_days(
                        &source,
                        market,
                        now.unix_ns,
                    );
                    let quality = self.f4_quality(market, &id, now.unix_ns);
                    adverse.push((id, days, quality));
                }
            }
            if let Some(derivation) = self.derivation.as_mut() {
                for (id, days, quality) in adverse {
                    derivation.set_adverse_days(&id, days);
                    derivation.set_f4_quality(&id, quality);
                }
            }
        }
        wall_mark(&mut part, report, "wall.tick.inputs.probe_daily.adverse");
        // Reads only the partitions whose generation moved, from the runner's
        // window (`daily_values.rs`, "The runner's window").
        let composition = &self.composition;
        if let Err(error) = self
            .grades
            .daily_values_mut()
            .refresh_since(&markets, |market| {
                super::daily_values::runner_values_since(
                    composition.boot.calendar(market),
                    local_date_of(market, now.unix_ns),
                )
            })
        {
            report.refuse("daily_values", "DAILY_VALUES_NOT_READ", error);
        }
        // A reader reaching before the window (module doc there): no value, shown.
        let before = self.grades.daily_values().before_window_reads();
        if before > 0 {
            let since: Vec<String> = markets
                .iter()
                .filter_map(|market| {
                    self.grades
                        .daily_values()
                        .since(*market)
                        .map(|since| format!("{} {since}", market.code()))
                })
                .collect();
            report.refuse(
                "daily_values",
                "DAILY_VALUES_BEFORE_WINDOW",
                format!(
                    "{before} reads of a session before the window ({}) since boot",
                    since.join(", ")
                ),
            );
        }
        // A morning universe refresh the restart has not taken (C1-4).
        self.universe_refresh_pending(report);
        // Reads only the bases' partitions whose generation moved
        // (`RegimeBasisBook::refresh`).
        if markets.contains(&MarketId::Us)
            && let Err(error) = self
                .regime_basis
                .refresh(self.composition.boot.calendar(MarketId::Us), now.unix_ns)
        {
            report.refuse("regime_basis", "REGIME_BASIS_NOT_READ", error);
        }
        if markets.contains(&MarketId::Kr)
            && let Err(error) = self.regime_basis.refresh_market(
                MarketId::Kr,
                self.composition.boot.calendar(MarketId::Kr),
                now.unix_ns,
            )
        {
            report.refuse("regime_basis", "REGIME_BASIS_NOT_READ", error);
        }
        // A basis row the conversion refused, said once when its partition
        // was read (`regime_basis.rs`, "A refused row").
        for refused in self.regime_basis.take_refused() {
            report.refuse("regime_basis", "REGIME_BASIS_ROW_REFUSED", refused);
        }
        wall_mark(&mut part, report, "wall.tick.inputs.probe_daily.values");
        let Some(root) = self.lake_root.clone() else {
            return;
        };
        // The past sessions' regular totals: a day whose generation moved,
        // or that entered the window, is read (`RegularSessionBook::refresh`).
        for market in markets.iter().copied() {
            match self
                .regular
                .refresh(&root, market, self.composition.boot.calendar(market), now)
            {
                Ok(read) => {
                    if !read.is_quiet() {
                        self.regular_read.push((market, read));
                    }
                }
                Err(error) => report.refuse(
                    "regular_sessions",
                    "REGULAR_SESSIONS_NOT_READ",
                    format!("{market}: {error}"),
                ),
            }
        }
        let names: Vec<String> = self
            .sources
            .iter()
            .filter(|(_, slot)| slot.daily.as_ref().is_some_and(|daily| daily.follows))
            .map(|(name, _)| name.clone())
            .collect();
        for name in names {
            match self.reopen_daily(&root, &name, now) {
                Ok(Some((opened, refused))) => {
                    // Contained to their instruments, never silent
                    // (`lake_daily.rs`, "A refused row").
                    if !refused.is_empty() {
                        report.refuse(
                            "daily_feed",
                            "DAILY_ROW_REFUSED",
                            format!("{name}: {}", RefusedRow::summary(&refused)),
                        );
                    }
                    report.daily_opened.push((name, opened));
                }
                Ok(None) => {}
                Err(error) => report.refuse(
                    "daily_feed",
                    "DAILY_FEED_NOT_REOPENED",
                    format!("{name}: {error}"),
                ),
            }
        }
        wall_mark(
            &mut part,
            report,
            "wall.tick.inputs.probe_daily.sessions_feeds",
        );
        // Reads only what moved since the last probe (`PriceBasisBook::
        // refresh`): the ledger when a `corporate_actions` generation moved,
        // and the `D1` partitions whose generation the daily ingest moved.
        // After the daily feeds reopened: the bar sources it reads are at
        // least as new as the bars this tick admits, so a new day of a lane a
        // row reaches is never of unknown basis — a cut — for want of a read
        // (`derive.rs`, "The price basis"). Without a lake root it has no
        // root either and reads nothing.
        if let Err(error) = self.grades.price_basis_mut().refresh(&markets, now.unix_ns) {
            report.refuse("price_basis", "PRICE_BASIS_NOT_READ", error);
        }
        wall_mark(
            &mut part,
            report,
            "wall.tick.inputs.probe_daily.price_basis",
        );
    }

    /// Every daily feed ([`DailyFeed`]) by source name, with the provenance
    /// of the generation it reads now — what its universe left out of it
    /// included (`SourceProvenance::universe`).
    pub fn daily_feeds(&self) -> Vec<(String, SourceProvenance)> {
        self.sources
            .iter()
            .filter(|(_, slot)| slot.daily.is_some())
            .map(|(name, slot)| (name.clone(), slot.source.provenance()))
            .collect()
    }

    /// Lets every tail read what the collector committed since its last probe
    /// (`LakeTailSource::refresh`, at most once per `TAIL_PROBE_NS`). A tail
    /// that could not read a partition keeps what it read and is reported
    /// (`TAIL_FEED_NOT_READ`): the tick goes on — management of open lots
    /// never waits behind a partition that cannot be read.
    fn refresh_tails(&mut self, now: Time, report: &mut TickReport) {
        for (name, slot) in &mut self.sources {
            if let Feed::Tail(tail) = &mut slot.source
                && let Err(error) = tail.refresh(now)
            {
                report.refuse(
                    "lake_tail",
                    "TAIL_FEED_NOT_READ",
                    format!("{name}: {error}"),
                );
            }
        }
    }

    /// One daily feed's probe ([`Runner::probe_daily`]): the provenance of
    /// the generation it opened and the rows of it the conversion refused —
    /// stated refused to the bar store (`lake_daily.rs`, "A refused row";
    /// a rewritten row lifts its refusal when its bar is admitted, `bars.rs`
    /// "Refused sessions") —, `None` when nothing changed.
    fn reopen_daily(
        &mut self,
        root: &Path,
        name: &str,
        now: Time,
    ) -> Result<Option<(SourceProvenance, Vec<RefusedRow>)>> {
        let Some(daily) = self.sources.get(name).and_then(|slot| slot.daily.as_ref()) else {
            return Ok(None);
        };
        let market = daily.feed.market;
        let [month, _] = months_of(market, now.unix_ns)?;
        let current = daily_partition(market, month)?;
        let target = if current != daily.partition && current_generation(root, &current)?.is_some()
        {
            current
        } else if current_generation(root, &daily.partition)? != Some(daily.generation) {
            daily.partition.clone()
        } else {
            return Ok(None);
        };
        let feed = daily.feed.clone();
        let source = LakeDailySource::open(
            root,
            &target,
            &feed.route,
            feed.provider.clone(),
            feed.ingest,
            self.composition.boot.calendar(market),
            &feed.instruments,
        )
        .map_err(composition)?;
        self.composition
            .cover(&feed.route, source.covered_sessions())
            .map_err(composition)?;
        let refused = source.refused().to_vec();
        RefusedRow::refuse_in(&refused, market, &mut self.bars);
        log_provisional(name, &target, source.provisional());
        let provenance = source.provenance();
        let generation = provenance.generation;
        let slot = self
            .sources
            .get_mut(name)
            .ok_or(HostError::Contract("a probed daily feed vanished"))?;
        slot.replace(
            Box::new(source),
            DailySlot {
                feed,
                partition: target,
                generation,
                follows: true,
            },
        )?;
        Ok(Some((provenance, refused)))
    }

    /// Sets what `view`'s instrument's session is measured against
    /// (`derive.rs` "Session activity", `regular_sessions.rs`) when the print
    /// the derivation sums of the view (`Derivation::session_print`) lies
    /// after the regular open of a date whose inputs are not set yet: the RVOL baseline and the X-1 floor, each as knowable at the
    /// session's regular open — so a seed and a live tick read the
    /// same — once per instrument and session. KR's floor is one reading per
    /// session (the §2 rule over the cohort's regular-session turnover at the
    /// month anchor); a US instrument's is its own, its regular volume's share
    /// of the consolidated day's volume. Inputs that
    /// cannot be stated, or that the derivation refuses, are reported
    /// (`SESSION_INPUTS_REFUSED`); the session is then published not ready.
    fn ensure_session_inputs(&mut self, view: &TruthView, refusals: &mut Vec<String>) {
        let Some(derivation) = self.derivation.as_ref() else {
            return;
        };
        // The print the derivation sums (`Derivation::session_print`).
        let Some(tape) = derivation.session_print(view) else {
            return;
        };
        let market = view.market;
        let session = local_datetime(tape.occurred_at_ns, market_tz(market)).date_naive();
        if derivation.has_session_inputs(&view.instrument, session) {
            return;
        }
        let calendar = self.composition.boot.calendar(market);
        let Some(cutoff) = liquidity_floor::session_cutoff(calendar, session) else {
            return;
        };
        if tape.occurred_at_ns <= cutoff {
            return;
        }
        let instrument = view.instrument.as_str();
        // On the session's share count (review E-X2): the ledger knowable at
        // the cutoff; none read = the volumes as stored; one that cannot be
        // read is no baseline, and says why.
        let baseline = match self.price_basis().share_actions(market, instrument, cutoff) {
            Some(Err(why)) => RvolBaseline::NotReady {
                reason: format!("the share actions of {instrument} cannot be read: {why}"),
                sessions: 0,
                skipped: 0,
            },
            actions => self.regular.rvol_baseline_on(
                market,
                calendar,
                instrument,
                session,
                cutoff,
                actions.and_then(|read| read.ok()).as_ref(),
            ),
        };
        let (floor, own_floor) = match market {
            MarketId::Kr => {
                if !self.kr_x1.contains_key(&session) {
                    let Some(latest) = liquidity_floor::previous_session(calendar, session) else {
                        refusals.push(format!(
                            "session_inputs: SESSION_INPUTS_REFUSED: the calendar cannot place \
                             the KR session before {session}"
                        ));
                        return;
                    };
                    let refs = self.grades.references();
                    let reading = self
                        .regular
                        .kr_x1_floor(calendar, latest, cutoff, |id, day| {
                            liquidity_floor::cap_as_of(refs, id, day, cutoff)
                        });
                    self.x1_set.push(reading.clone());
                    if let Some(oldest) = session.checked_sub_days(Days::new(10)) {
                        self.kr_x1.retain(|held, _| *held >= oldest);
                    }
                    self.kr_x1.insert(session, reading);
                }
                (self.kr_x1[&session].floor.clone(), None)
            }
            MarketId::Us => {
                let bars = &self.bars;
                let floor =
                    self.regular
                        .us_x1_floor(calendar, instrument, session, cutoff, |day| {
                            consolidated_volume(bars, market, instrument, day, cutoff)
                        });
                (floor.clone(), Some(floor))
            }
        };
        let inputs = match SessionInputs::from_readings(market, &baseline, &floor) {
            Ok(inputs) => inputs,
            Err(error) => {
                refusals.push(format!(
                    "session_inputs: SESSION_INPUTS_REFUSED: {instrument} {session}: {error}"
                ));
                return;
            }
        };
        // The past sessions' profiles the intraday setups read (`derive.rs`, "Intraday
        // setups"): on the session's share count, as the baseline.
        let profiles = match self.price_basis().share_actions(market, instrument, cutoff) {
            Some(Err(why)) => Err((
                "RVOL_TOD_SHARE_ACTIONS_UNREADABLE",
                1,
                format!("the share actions of {instrument} cannot be read: {why}"),
            )),
            actions => self.regular.tod_profiles_on(
                market,
                calendar,
                instrument,
                session,
                cutoff,
                actions.and_then(|read| read.ok()).as_ref(),
            ),
        };
        if let Some(derivation) = self.derivation.as_mut() {
            derivation.set_tod_profiles(&view.instrument, session, profiles);
        }
        if let Some(derivation) = self.derivation.as_mut()
            && let Err(error) =
                derivation.set_session_inputs(&view.instrument, market, session, inputs)
        {
            refusals.push(format!(
                "session_inputs: SESSION_INPUTS_REFUSED: {} {session}: {error}",
                view.instrument
            ));
            return;
        }
        // The display pass's copy of the floor the session measures against
        // (`runner_facts.rs`): KR the session's reading, US the instrument's.
        let held = match market {
            MarketId::Kr => self.kr_x1.get(&session).map(|reading| {
                let floor = HeldFloor {
                    market,
                    floor: reading.floor.clone(),
                    anchor: reading.anchor,
                    as_of_ns: reading.cutoff_ns,
                    computed_at_ns: view.decision_at_ns,
                };
                (None, floor)
            }),
            MarketId::Us => own_floor.clone().map(|floor| {
                let floor = HeldFloor {
                    market,
                    floor,
                    anchor: None,
                    as_of_ns: cutoff,
                    computed_at_ns: view.decision_at_ns,
                };
                (Some(view.instrument.as_str()), floor)
            }),
        };
        if let Some((instrument, floor)) = held {
            hold_floor(&mut self.held_floors, session, instrument, floor);
        }
        self.inputs_set.push(SessionInputsRecord {
            instrument: view.instrument.clone(),
            market,
            session,
            cutoff_ns: cutoff,
            baseline,
            floor: own_floor,
        });
    }

    /// Drains common truth at `at` and walks every view in delivery order:
    /// into the bar store, then to the derivation, whose facts are published
    /// and drained in turn, until a drain yields no view (module doc, step 3;
    /// `derive.rs`). The derivation's refusal of a view, and a refused
    /// publication, are reported in `refusals` and the drain goes on: a
    /// derivation that refuses changes nothing, and replays refuse alike.
    fn drain_truth(
        &mut self,
        at: Time,
        refusals: &mut Vec<String>,
        mid: &mut dyn FnMut() -> Result<()>,
    ) -> Result<Drained> {
        let mut drained = Drained::default();
        let mut last_routes: BTreeMap<String, usize> = BTreeMap::new();
        for round in 0..DERIVE_ROUNDS {
            drained.rounds = round + 1;
            let part = std::time::Instant::now();
            let views = self.composition.drain(at).map_err(composition)?;
            drained.spent_ns[0] += part.elapsed().as_nanos();
            if views.is_empty() {
                return Ok(drained);
            }
            let mut derived = Vec::new();
            for view in &views {
                mid()?;
                let part = std::time::Instant::now();
                drained.bar_refusals += self.observe_view(view);
                self.ensure_session_inputs(view, refusals);
                drained.spent_ns[1] += part.elapsed().as_nanos();
                let part = std::time::Instant::now();
                if let Some(derivation) = self.derivation.as_mut() {
                    // The board the regime is read on, as of the view (SB-56,
                    // `derive_regime.rs` "Boards"), as the relative strength's (`rs_index`).
                    if derivation.reads_boards(view.market) {
                        derivation.set_board(
                            &view.instrument,
                            super::derive_grade::board_of(
                                self.grades.references(),
                                view.market,
                                &view.instrument,
                                view.decision_at_ns,
                            ),
                        );
                    }
                    // The daily facts on the grade's price basis (`derive.rs`).
                    match derivation.on_view_on(view, &self.bars, self.grades.price_basis()) {
                        Ok(facts) => derived.extend(facts),
                        Err(error) => refusals.push(format!(
                            "derive.on_view: DERIVATION_REFUSED: {} at {}: {error}",
                            view.instrument, view.decision_at_ns
                        )),
                    }
                }
                drained.spent_ns[2] += part.elapsed().as_nanos();
            }
            drained.views.extend(views);
            if derived.is_empty() {
                return Ok(drained);
            }
            let count = derived.len();
            if round + 1 == DERIVE_ROUNDS {
                last_routes = derived.iter().fold(BTreeMap::new(), |mut by, fact| {
                    *by.entry(fact.route.clone()).or_insert(0usize) += 1;
                    by
                });
            }
            let part = std::time::Instant::now();
            let published = self.composition.publish_derived(derived, at);
            drained.spent_ns[3] += part.elapsed().as_nanos();
            if let Err(error) = published {
                refusals.push(format!(
                    "derive.publish: DERIVED_FACTS_REFUSED: {count} facts: {error}"
                ));
                return Ok(drained);
            }
            drained.derived += count;
        }
        // Still deriving after the bound (10-20 boot: the first boot whose facts were admitted
        // stopped the runner here before it served). The facts of the last round are published and
        // drain on the next tick; the routes that kept deriving are named so the cascade can be
        // read, instead of the whole step failing.
        refusals.push(format!(
            "derive.drain: DERIVATION_UNSETTLED: still deriving after {DERIVE_ROUNDS} drains — last round by route {last_routes:?}"
        ));
        Ok(drained)
    }

    /// Preserve daily observations in computation history, even when latest
    /// serving truth ignores an older event. Revisit the affected instruments.
    /// A re-delivered datum earns no provider observation and emits no raw
    /// view, but a history restated at boot may become knowable after the
    /// recorded step that first saw the datum. The canonical derivation's PIT
    /// and generation checks decide whether there is anything new to publish.
    /// This is bounded by this step's inputs and also runs during replay.
    fn refresh_daily_inputs(
        &mut self,
        inputs: &[Journaled],
        observed: &[TruthView],
        at: Time,
        refusals: &mut Vec<String>,
    ) -> Result<Drained> {
        // Normal views already called on_view through drain_truth. An input
        // that changed unserved history, or emitted no view, needs this path.
        let seen: BTreeSet<_> = observed
            .iter()
            .map(|view| (view.market.code(), view.instrument.as_str()))
            .collect();
        let mut touched = BTreeMap::new();
        let mut refreshed = Drained::default();
        let daily = CapabilityId("OHLCV.D1".into());
        for journaled in inputs {
            if !matches!(journaled.outcome, Outcome::Applied) {
                continue;
            }
            if let RuntimeInput::Fact { fact } = &journaled.input
                && self
                    .composition
                    .boot
                    .config
                    .bindings
                    .iter()
                    .any(|binding| binding.route == fact.route && binding.capability == "OHLCV.D1")
            {
                // This is history intake, not another provider observation or
                // an overwrite of latest serving truth. Common truth already
                // validated/routed the actual input; the store enforces PIT,
                // quality, revision, capacity and immutable-bar contracts.
                let changed = match self.bars.admit(&daily, fact, at.unix_ns) {
                    Ok(super::Admitted::Appended | super::Admitted::Revised { .. }) => true,
                    Ok(_) => false,
                    Err(error) => {
                        if !matches!(
                            error,
                            BarRejected::CapacityUnset(_)
                                | BarRejected::CalendarBoundedTimeframe(_)
                        ) {
                            refreshed.bar_refusals += 1;
                        }
                        false
                    }
                };
                if changed || !seen.contains(&(fact.market.code(), fact.instrument.as_str())) {
                    touched.insert((fact.market.code(), fact.instrument.clone()), fact.market);
                }
            }
        }
        if self.derivation.is_none() {
            return Ok(refreshed);
        }
        let mut facts = Vec::new();
        for ((_, instrument), market) in touched {
            let view = self
                .composition
                .view(market, &instrument, 0, at.unix_ns)
                .map_err(composition)?;
            // A served print of the view is summed: its session's inputs first,
            // as the drain sets them (`Runner::ensure_session_inputs`).
            self.ensure_session_inputs(&view, refusals);
            match self
                .derivation
                .as_mut()
                .expect("derivation checked")
                .on_view_on(&view, &self.bars, self.grades.price_basis())
            {
                Ok(derived) => facts.extend(derived),
                Err(error) => refusals.push(format!(
                    "derive.daily_refresh: DERIVATION_REFUSED: {instrument} at {}: {error}",
                    at.unix_ns,
                )),
            }
        }
        if facts.is_empty() {
            return Ok(refreshed);
        }
        let count = facts.len();
        if let Err(error) = self.composition.publish_derived(facts, at) {
            refusals.push(format!(
                "derive.daily_refresh: DERIVED_FACTS_REFUSED: {count} facts: {error}",
            ));
            return Ok(refreshed);
        }
        let mut drained = self.drain_truth(at, refusals, &mut || Ok(()))?;
        drained.bar_refusals += refreshed.bar_refusals;
        drained.derived += count;
        Ok(drained)
    }

    /// Steps ①–②: the backlog, the sources' due inputs merged on
    /// availability, then the due session closes — at most `budget.inputs`,
    /// each applied and journaled.
    fn drain_inputs(
        &mut self,
        now: Time,
        budget: TickBudget,
        report: &mut TickReport,
    ) -> Result<Vec<Journaled>> {
        let mut journal = Vec::new();
        let mut halted = false;
        // The drain's parts on the wall clock (`wall.tick.inputs.drain.*`): reading the sources'
        // heads, picking the earliest due one, applying it to common truth (2026-10-25 scale run:
        // the drain was ~70 % of a step and nothing said which part).
        let mut next_ns = 0u128;
        let mut pick_ns = 0u128;
        let mut apply_ns = 0u128;
        while journal.len() < budget.inputs
            && !halted
            && let Some(fact) = self.backlog.pop_front()
        {
            let input = RuntimeInput::Fact { fact };
            let outcome = self.apply(input.clone(), now, report);
            halted = matches!(outcome, Outcome::Backpressured { .. });
            journal.push(Journaled {
                source: BACKLOG_SOURCE.to_owned(),
                index: None,
                input,
                outcome,
            });
        }
        let mut exhausted = false;
        while journal.len() < budget.inputs && !halted {
            let part = std::time::Instant::now();
            for slot in self.sources.values_mut() {
                if slot.head.is_none() {
                    slot.head = slot.source.next(now).map_err(composition)?;
                }
            }
            next_ns += part.elapsed().as_nanos();
            let part = std::time::Instant::now();
            // SB-40 (a): a market's pinned preceding month delivers before its
            // active daily feed, whatever their ingest instants — a month
            // re-committed after the current one (10-12 04:06, US 2026-09)
            // would otherwise reach the weekly roll-up after the newer days,
            // which refuses them (PARTIAL_BATCH, `OHLCV.W1` DEGRADED).
            // Only a head that is due holds the feed: one drawn ahead of its
            // time must not stall the active day.
            let history_pending: std::collections::HashSet<MarketId> = self
                .sources
                .values()
                .filter(|slot| {
                    slot.head
                        .as_ref()
                        .is_some_and(|input| input_instant(input, now) <= now.unix_ns)
                })
                .filter_map(|slot| slot.daily.as_ref())
                .filter(|daily| !daily.follows)
                .map(|daily| daily.feed.market)
                .collect();
            // A head a splice drew ahead of its time waits until it is due.
            let pick = self
                .sources
                .iter()
                .filter(|(_, slot)| {
                    !slot.daily.as_ref().is_some_and(|daily| {
                        daily.follows && history_pending.contains(&daily.feed.market)
                    })
                })
                .filter_map(|(name, slot)| {
                    slot.head
                        .as_ref()
                        .map(|input| (input_instant(input, now), name.clone()))
                })
                .filter(|(instant, _)| *instant <= now.unix_ns)
                .min();
            pick_ns += part.elapsed().as_nanos();
            let Some((_, name)) = pick else {
                exhausted = true;
                break;
            };
            let slot = self
                .sources
                .get_mut(&name)
                .ok_or(HostError::Contract("a picked source vanished"))?;
            let input = slot
                .head
                .take()
                .ok_or(HostError::Contract("a picked source has no input"))?;
            let index = slot.next;
            slot.next += 1;
            if let RuntimeInput::Fact { fact } = &input {
                slot.watermark_ns = Some(
                    slot.watermark_ns
                        .map_or(fact.available_at_ns, |mark| mark.max(fact.available_at_ns)),
                );
            }
            let part = std::time::Instant::now();
            let outcome = self.apply(input.clone(), now, report);
            apply_ns += part.elapsed().as_nanos();
            halted = matches!(outcome, Outcome::Backpressured { .. });
            journal.push(Journaled {
                source: name,
                index: Some(index),
                input,
                outcome,
            });
        }
        if exhausted && !halted {
            let markets: Vec<MarketId> = self
                .accounts
                .iter()
                .map(|account| account.key.market())
                .collect();
            for market in markets {
                if journal.len() >= budget.inputs {
                    break;
                }
                let Some(close_ns) = self.close_due(market, now)? else {
                    continue;
                };
                let input = RuntimeInput::SessionClose {
                    market,
                    session_close_ns: close_ns,
                };
                let outcome = self.apply(input.clone(), now, report);
                if !matches!(outcome, Outcome::Refused { .. }) {
                    self.closes.insert(market.code().to_owned(), close_ns);
                }
                journal.push(Journaled {
                    source: CALENDAR_SOURCE.to_owned(),
                    index: None,
                    input,
                    outcome,
                });
            }
        }
        let wall_ns = |ns: u128| u64::try_from(ns).unwrap_or(u64::MAX);
        let count_x1e6 = |n: usize| {
            u64::try_from(n)
                .unwrap_or(u64::MAX)
                .saturating_mul(1_000_000)
        };
        report.stage_ns.extend([
            ("wall.tick.inputs.drain.next", wall_ns(next_ns)),
            ("wall.tick.inputs.drain.pick", wall_ns(pick_ns)),
            ("wall.tick.inputs.drain.apply", wall_ns(apply_ns)),
            (
                "wall.tick.inputs.drain.inputs_x1e6",
                count_x1e6(journal.len()),
            ),
            (
                "wall.tick.inputs.drain.sources_x1e6",
                count_x1e6(self.sources.len()),
            ),
        ]);
        Ok(journal)
    }

    /// Applies one input to common truth; facts the queue hands back go to
    /// the backlog.
    fn apply(&mut self, input: RuntimeInput, now: Time, report: &mut TickReport) -> Outcome {
        match self.composition.apply(input, truth_time(now)) {
            Ok(returned) if returned.is_empty() => Outcome::Applied,
            Ok(returned) => {
                let count = returned.len();
                self.backlog.extend(returned);
                Outcome::Backpressured { returned: count }
            }
            Err(error) => {
                report.refuse("composition.apply", "INPUT_REFUSED", &error);
                Outcome::Refused {
                    reason: error.to_string(),
                }
            }
        }
    }

    /// The session close of `market` due at `now`, if it has not been applied.
    fn close_due(&self, market: MarketId, now: Time) -> Result<Option<i64>> {
        let calendar = self.composition.boot.calendar(market);
        let Some(session) = session_on(calendar, local_date(market, now.unix_ns))? else {
            return Ok(None);
        };
        let applied = self
            .closes
            .get(market.code())
            .is_some_and(|closed| *closed >= session.close_ns);
        Ok((session.close_ns <= now.unix_ns && !applied).then_some(session.close_ns))
    }

    /// Step ③'s observation of one view: into the bar store, and the
    /// instrument's market and latest execution-critical event. Returns how
    /// many bars the store refused.
    fn observe_view(&mut self, view: &TruthView) -> usize {
        let mut refused = 0;
        for (_, outcome) in self.bars.observe(view) {
            if let Err(error) = outcome
                && !matches!(
                    error,
                    BarRejected::CapacityUnset(_) | BarRejected::CalendarBoundedTimeframe(_)
                )
            {
                refused += 1;
            }
        }
        self.markets.insert(view.instrument.clone(), view.market);
        self.marks.observe(view);
        if let Some(critical) = self.critical.get(view.market.code())
            && let Some(at_ns) = view.execution_market_event_ns(critical)
        {
            self.market_events.insert(view.instrument.clone(), at_ns);
        }
        // The HOT demand's precedence hints (`hot_set.rs`): a view that does
        // not know one keeps the last one known.
        let hints = super::discovery::view_hints(view);
        if let Some(atr) = hints.atr {
            self.view_atr.insert(view.instrument.clone(), atr);
        }
        // A person's playbook zone (§9-3 X3, [`Runner::band_statements`]).
        if let Some(band) = super::human::playbook_band(view) {
            self.band_statements.insert(view.instrument.clone(), band);
        }
        if let Some(lines) = hints.setup_lines {
            self.setup_lines.insert(view.instrument.clone(), lines);
            // A judged day replaces its WATCH list: one naming none clears it.
            match super::discovery::view_watch(view) {
                Some(d_atr) => {
                    self.setup_watch.insert(view.instrument.clone(), d_atr);
                }
                None => {
                    self.setup_watch.remove(&view.instrument);
                }
            }
        }
        refused
    }

    /// The instruments of a person's orders the latest tick left unplaced, by market
    /// (`hot_set.rs` [`super::hot_set::person_entries`]; §9-3, audit #4 HIGH-1).
    pub fn human_claims(&self) -> &BTreeMap<String, MarketId> {
        &self.human_claims
    }

    /// The `SETUP_WATCH` claims (`hot_set.rs`, "The watch list"; B v1): every instrument whose
    /// latest judged day names a WATCH pair (`D1_WATCH`, its nearest distance), and every member
    /// of the ranking lists with a setup pair — a candidate-shaped one (distance 0) or a WATCH one
    /// (`RANK_SURGE`), and every instrument of a rebuy watch in force (`REBUY_WATCH`, distance 0;
    /// G2 strategy audit M1). An instrument no view placed on a market is not claimed (a rebuy
    /// watch's is its lot's), nor one the §2 gate did not admit on its latest session
    /// ([`Runner::judge_watch`]): it can never become a candidate, so it takes no slot (lead 08
    /// 2026-10-14).
    pub fn watch_claims(&self) -> Vec<super::hot_set::WatchClaim> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let milli = |d_atr: f64| (d_atr * 1_000.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
        let mut claims: BTreeMap<String, super::hot_set::WatchClaim> = BTreeMap::new();
        for (instrument, d_atr) in &self.setup_watch {
            let Some(market) = self.markets.get(instrument).copied() else {
                continue;
            };
            claims.insert(
                instrument.clone(),
                super::hot_set::WatchClaim {
                    market,
                    instrument_id: instrument.clone(),
                    distance_atr_milli: milli(*d_atr),
                    source: "D1_WATCH",
                },
            );
        }
        for book in [&self.rank_book, &self.us_rank_book] {
            for instrument in book.members.keys() {
                let Some(market) = self.markets.get(instrument).copied() else {
                    continue;
                };
                let shaped = self
                    .setup_lines
                    .get(instrument)
                    .is_some_and(|lines| !lines.is_empty());
                let distance = if shaped {
                    Some(0)
                } else {
                    self.setup_watch.get(instrument).map(|d_atr| milli(*d_atr))
                };
                let Some(distance_atr_milli) = distance else {
                    continue;
                };
                claims.insert(
                    instrument.clone(),
                    super::hot_set::WatchClaim {
                        market,
                        instrument_id: instrument.clone(),
                        distance_atr_milli,
                        source: "RANK_SURGE",
                    },
                );
            }
        }
        // G2 strategy audit M1 (lead 10-18): a rebuy watch keeps its instrument read for the
        // watch's sessions — the nearest claim (distance 0), so the watch list's K never crowds it
        // out and a support setup's intraday judgement and trigger reach it.
        for (instrument, market) in &self.rebuy_watch {
            claims.insert(
                instrument.clone(),
                super::hot_set::WatchClaim {
                    market: *market,
                    instrument_id: instrument.clone(),
                    distance_atr_milli: 0,
                    source: "REBUY_WATCH",
                },
            );
        }
        keep_admitted(claims.into_values().collect(), &self.watch_gate)
    }

    /// The §2 verdict of every instrument the watch list would claim (lead 08 2026-10-14;
    /// [`Runner::watch_claims`]): the `SETUP_WATCH` names, the ranking lists' members and the
    /// rebuy watches' instruments (read from the management runtime here, G2 audit M1), each
    /// judged by the discoveries' own gates (`gate_kr_discoveries`, `gate_us_discoveries`) on the
    /// latest session completed at `at_ns` — once per session, kept while claimable — and a
    /// refusal reported once ([`TickReport::watch_excluded`]). The gate is the one floor: the KR
    /// deployment's universe is every lake `D1` id (`deploy.rs` `LAKE_D1`), so without it a name
    /// under the market cap or the liquidity floor took a slot it could never trade. One the
    /// calendar cannot place takes none either.
    fn judge_watch(&mut self, at_ns: i64, report: &mut TickReport) {
        let mut wanted: BTreeMap<String, (MarketId, &'static str)> = BTreeMap::new();
        for instrument in self.setup_watch.keys() {
            if let Some(market) = self.markets.get(instrument).copied() {
                wanted.insert(instrument.clone(), (market, "D1_WATCH"));
            }
        }
        for book in [&self.rank_book, &self.us_rank_book] {
            for instrument in book.members.keys() {
                if let Some(market) = self.markets.get(instrument).copied() {
                    wanted
                        .entry(instrument.clone())
                        .or_insert((market, "RANK_SURGE"));
                }
            }
        }
        // G2 strategy audit M1: the rebuy watches in force now ([`Runner::watch_claims`]).
        self.rebuy_watch = self.manage.rebuy_watched(&self.bars, at_ns);
        for (instrument, market) in &self.rebuy_watch {
            wanted.insert(instrument.clone(), (*market, "REBUY_WATCH"));
        }
        let composition = &self.composition;
        let (sources, markets, derivation) =
            (&self.sources, &self.markets, self.derivation.as_ref());
        let (bars, grades, lake) = (&self.bars, &self.grades, &self.lake_inputs);
        let universe_gate = &mut self.universe_gate;
        // The KR cross-section the floor reads, built once and only when a KR name is judged.
        let mut kr_universe: Option<Vec<&str>> = None;
        // G2 strategy audit M11: the junk verdicts of this pass, for the day census.
        let mut junk_judged: Vec<(MarketId, NaiveDate, String, &'static str)> = Vec::new();
        let refused = watch_gate_pass(
            &mut self.watch_gate,
            wanted,
            |market| completed_session(composition.boot.calendar(market), at_ns),
            |instrument, market, session| {
                let calendar = composition.boot.calendar(market);
                let floors = match market {
                    MarketId::Kr => {
                        let universe = kr_universe.get_or_insert_with(|| {
                            universe_of(sources, markets, derivation, MarketId::Kr)
                        });
                        let inputs = GateInputs {
                            bars,
                            refs: grades.references(),
                            lake,
                            values: grades.daily_values(),
                            calendar,
                            universe: universe.as_slice(),
                        };
                        universe_gate
                            .judge(&inputs, instrument, session, at_ns)
                            .map(|_| ())
                    }
                    MarketId::Us => {
                        let reading = us_universe_gate::judge(
                            bars,
                            grades.references(),
                            grades.daily_values(),
                            calendar,
                            instrument,
                            session,
                            at_ns,
                        );
                        match us_universe_gate::exclusion_code(reading.verdict) {
                            None => Ok(()),
                            Some(code) => Err((code, us_universe_gate::detail(&reading, session))),
                        }
                    }
                };
                // FLOW-1018 §1-1 (T1.1): the junk filter, once the floors admit it.
                floors.and_then(|()| {
                    let junk =
                        junk_filter::judge_at(lake, market, instrument, (session, calendar), at_ns);
                    junk_judged.push((
                        market,
                        session,
                        instrument.to_owned(),
                        junk_filter::census_class(&junk),
                    ));
                    junk.exclusion().map_or(Ok(()), Err)
                })
            },
        );
        report.watch_excluded.extend(refused);
        report.junk_judged.extend(junk_judged);
        self.floors_set.extend(self.universe_gate.take_computed());
    }

    /// FLOW-1018 §1-1 (G2 strategy audit M11): folds a tick's junk verdicts into the day census —
    /// each instrument's latest class per (market, session), the two newest sessions of a market
    /// kept — and answers the health of every (market, session) whose census moved
    /// (`junk_filter::health`; observation `JUNK_HEALTH`).
    fn fold_junk_census(
        &mut self,
        judged: Vec<(MarketId, NaiveDate, String, &'static str)>,
    ) -> Vec<junk_filter::JunkHealth> {
        let mut moved: BTreeSet<(&'static str, NaiveDate)> = BTreeSet::new();
        for (market, session, instrument, class) in judged {
            let key = (market.code(), session);
            let (_, day) = self
                .junk_census
                .entry(key)
                .or_insert_with(|| (market, BTreeMap::new()));
            if day.insert(instrument, class) != Some(class) {
                moved.insert(key);
            }
        }
        for market in [MarketId::Kr, MarketId::Us] {
            let sessions: Vec<NaiveDate> = self
                .junk_census
                .keys()
                .filter(|(code, _)| *code == market.code())
                .map(|(_, session)| *session)
                .collect();
            for old in sessions.iter().rev().skip(2) {
                self.junk_census.remove(&(market.code(), *old));
                moved.remove(&(market.code(), *old));
            }
        }
        moved
            .into_iter()
            .filter_map(|key| {
                self.junk_census
                    .get(&key)
                    .map(|(market, day)| junk_filter::health(*market, key.1, day.values().copied()))
            })
            .collect()
    }

    /// What the HOT demand states of `record` beside its tier
    /// (`hot_set.rs`, "Precedence inside a rank"; lead 46, 2026-10-12): the
    /// instrument's latest ATR, the capital rank of its pair as the planner
    /// reads it ([`super::plan::rank_of`]: the pinned `setup_priority` row of
    /// the deployed package's variant; `None` for a pair the table does not
    /// rank or a package that is not a setup package), and the entry line its
    /// judged day published for its pair (`OBSERVING` candidates only use it).
    pub fn demand_hints(&self, record: &CandidateRecord) -> CandidateHints {
        let id = record.id();
        let instrument = id.instrument_id();
        let pair = self
            .active
            .members
            .get(id.strategy_id())
            .filter(|member| {
                member.verified.compiled.frozen.ir.identity.version == id.strategy_version()
            })
            .and_then(|member| {
                let compiled = &member.verified.compiled;
                let rule = compiled
                    .frozen
                    .ir
                    .discovery
                    .policy_ref
                    .as_ref()
                    .and_then(DiscoveryRule::of)
                    .filter(|rule| rule.kind() == DiscoveryKind::Setups)?;
                let pair = rule.pair_of_scope(id.structural_scope())?;
                Some((compiled, pair))
            });
        CandidateHints {
            atr: self.view_atr.get(instrument).copied(),
            setup_rank: pair.and_then(|(compiled, (setup, timing))| {
                super::plan::rank_of(self.setup_priority.as_ref(), compiled, setup, timing)
                    .ok()
                    .flatten()
            }),
            setup_line: pair.and_then(|(_, pair)| {
                self.setup_lines
                    .get(instrument)
                    .and_then(|lines| lines.get(&pair))
                    .copied()
            }),
            // `hot_set` `STARTER_ENTRY`: the package test `starter_drafts` applies, KR
            // and US alike (lead 46 2026-10-13: the starter is confirmed by a socket print in
            // either market), with the band its starter is judged in (lead 6e D9: the slot is an
            // in-band one's; a setup pair's band is its rule's, no Family read).
            starter: self
                .active
                .members
                .get(id.strategy_id())
                .filter(|member| {
                    member.verified.compiled.frozen.ir.identity.version == id.strategy_version()
                })
                .and_then(|member| {
                    let ir = &member.verified.compiled.frozen.ir;
                    (plans_starter(&ir.capital_policy) && takes_starter(ir, id))
                        .then(|| super::plan::starter_band_bp(ir, id, None))
                }),
        }
    }

    /// The boot's views (module doc, "Boot" step 6): common truth's view at
    /// `at_ns` of every instrument a view has shown since the boot — the
    /// journal replay's and the daily warmup's included — that the tick's own
    /// views do not carry and that has no open candidate of a deployed member's version, or whose
    /// views were withheld while a restated daily feed caught up, in id order
    /// (`delivery_seq` 0: none of them is a delivery). A candidate of a version held `NO_NEW`
    /// beside its strategy's member, or of a strategy the set no longer deploys, is no member's:
    /// the members discover on its instrument at the boot as on any other (2026-10-28 — install
    /// 20261028g re-versioned the packages and their new versions discovered nothing at the boot
    /// on every instrument an old version's waiting candidate held, until its next fact).
    fn boot_views(&self, drained: &[TruthView], at_ns: i64) -> Result<Vec<TruthView>> {
        let carried: BTreeSet<&str> = drained.iter().map(|v| v.instrument.as_str()).collect();
        let mut views = Vec::new();
        for (instrument, market) in &self.markets {
            if carried.contains(instrument.as_str())
                || (!self.withheld.contains(instrument)
                    && self
                        .scan
                        .candidates()
                        .open_for_instrument(instrument)
                        .iter()
                        .any(|record| self.member_version(record.id())))
            {
                continue;
            }
            views.push(
                self.composition
                    .view(*market, instrument, 0, at_ns)
                    .map_err(composition)?,
            );
        }
        Ok(views)
    }

    /// Whether `id` is of its strategy's deployed member's version (not a version held `NO_NEW`
    /// beside it, nor a strategy the set no longer deploys).
    fn member_version(&self, id: &stock_domain::candidate::CandidateId) -> bool {
        self.active
            .members
            .get(id.strategy_id())
            .is_some_and(|member| {
                member.verified.compiled.frozen.ir.identity.version == id.strategy_version()
            })
    }

    /// [`TickReport::setups_not_healthy`] of `views`: each view whose
    /// `STRUCTURE.SETUPS` fact is below `HEALTHY`, with the worst of the last
    /// [`super::derive::SETUPS_WINDOW`] completed daily bars the store holds
    /// (the fact's window).
    fn note_setups_quality(&self, views: &[TruthView], report: &mut TickReport) {
        let setups = CapabilityId(super::derive::SETUPS.to_owned());
        let daily = CapabilityId("OHLCV.D1".to_owned());
        for view in views {
            let Some(quality) = view
                .capabilities
                .get(&setups)
                .map(|state| state.quality)
                .filter(|quality| *quality != Quality::Healthy)
            else {
                continue;
            };
            if !view.facts.contains_key(&setups) {
                continue;
            }
            let bars: Vec<_> = self
                .bars
                .completed(&view.instrument, Timeframe::D1)
                .collect();
            let window = &bars[bars.len().saturating_sub(super::derive::SETUPS_WINDOW)..];
            let Some(last) = window.last() else {
                continue;
            };
            let day =
                |bar: &super::bars::CompletedBar<'_>| local_date(view.market, bar.bar.ts_ns());
            let session = day(last);
            let below = window
                .iter()
                .filter(|bar| bar.provenance.quality != Quality::Healthy)
                .count();
            // The worst bar: the most recent one of the lowest quality met.
            let worst = window
                .iter()
                .filter(|bar| bar.provenance.quality != Quality::Healthy)
                .max_by_key(|bar| (quality_rank(bar.provenance.quality), bar.bar.ts_ns()));
            let route = view
                .facts
                .get(&daily)
                .map_or("OHLCV.D1", |fact| fact.route.as_str());
            let worst_said = worst.map_or_else(
                || "no window bar below HEALTHY in the store".to_owned(),
                |bar| {
                    format!(
                        "worst bar {} {} ({route} r{})",
                        day(bar),
                        bar.provenance.quality.code(),
                        bar.provenance.revision
                    )
                },
            );
            report.setups_not_healthy.push(SetupsNotHealthy {
                instrument: view.instrument.clone(),
                market: view.market,
                session,
                quality,
                detail: format!(
                    "{} {} as of {session}: {worst_said}; {below}/{} window bars below HEALTHY",
                    super::derive::SETUPS,
                    quality.code(),
                    window.len()
                ),
            });
        }
    }

    /// The instruments of `OBSERVING` candidates — those that turned
    /// `OBSERVING` at `at_ns` only, when given (module doc, "Scenario
    /// follow-up").
    fn observing_instruments(&self, at_ns: Option<i64>) -> BTreeSet<String> {
        self.scan
            .candidates()
            .iter()
            .filter(|record| record.state() == CandidateState::Observing)
            .filter(|record| at_ns.is_none_or(|at| record.observing_at_ns() == Some(at)))
            .map(|record| record.id().instrument_id().to_owned())
            .collect()
    }

    /// Common truth's view at `at_ns` of each instrument `owed` that `carried`
    /// does not carry and whose market is known, in id order (`delivery_seq`
    /// 0: none is a delivery) — module doc, "Scenario follow-up".
    fn followup_views(
        &self,
        owed: &BTreeSet<String>,
        carried: &[TruthView],
        at_ns: i64,
    ) -> Result<Vec<TruthView>> {
        let shown: BTreeSet<&str> = carried.iter().map(|v| v.instrument.as_str()).collect();
        let mut views = Vec::new();
        for instrument in owed {
            if shown.contains(instrument.as_str()) {
                continue;
            }
            let Some(market) = self.markets.get(instrument) else {
                continue;
            };
            views.push(
                self.composition
                    .view(*market, instrument, 0, at_ns)
                    .map_err(composition)?,
            );
        }
        Ok(views)
    }

    /// Whether a daily source still holds a fact due at the boot's
    /// instant — its next input, or one the queue handed back — after the
    /// tick's inputs (module doc, "Boot" step 6). A feed found without one
    /// is caught up for good: what it holds beyond the boot's instant is
    /// delivered as any feed's is.
    fn catching_up(&mut self) -> Result<bool> {
        if self.catch_up.is_empty() {
            return Ok(false);
        }
        let boot = Time {
            monotonic_ns: self.boot_ns,
            unix_ns: self.boot_ns,
        };
        let routes: BTreeSet<&str> = self
            .catch_up
            .iter()
            .filter_map(|name| {
                self.sources
                    .get(name)
                    .and_then(|slot| slot.daily.as_ref())
                    .map(|daily| daily.feed.route.as_str())
            })
            .collect();
        if self
            .backlog
            .iter()
            .any(|fact| routes.contains(fact.route.as_str()))
        {
            return Ok(true);
        }
        let mut caught_up = Vec::new();
        for name in &self.catch_up {
            let Some(slot) = self.sources.get_mut(name) else {
                caught_up.push(name.clone());
                continue;
            };
            // Taken as the drain takes a head: held until it is applied.
            if slot.head.is_none() {
                slot.head = slot.source.next(boot).map_err(composition)?;
            }
            let due = slot
                .head
                .as_ref()
                .is_some_and(|input| input_instant(input, boot) <= self.boot_ns);
            if !due {
                caught_up.push(name.clone());
            }
        }
        for name in caught_up {
            self.catch_up.remove(&name);
        }
        Ok(!self.catch_up.is_empty())
    }

    /// ⑥¾ A person's orders (`plan/impl/STAGE-BOUNDARIES.md` §9-3, lead 6e 2026-10-14): every
    /// unresolved order handoff of the runner's accounts that this tick can answer, resolved in
    /// its commit ([`HumanResolution`]). One past its TTL is `EXPIRY` — or, held back by a brake
    /// that clears by itself when its TTL ran out, that brake's `REFUSED` ([`timed_out`]). On a
    /// deciding tick a `NEW_ENTRY` or an `ADD` is placed as the person asked
    /// ([`Runner::place_entry`], [`Runner::place_add`]) — `ISSUED`, `REFUSED` with its code, or
    /// held back, its wait stated ([`placed`]); an exits-first or catching-up tick places none,
    /// and the handoff waits for the next, its TTL permitting. A `STOP_RAISE`, a `TP_LINE` and an
    /// `ORDER_CANCEL` act on any tick ([`Runner::raise_stop`], [`Runner::apply_tp_line`],
    /// [`Runner::cancel_order`]); an
    /// `ORDER_MODIFY` follows its own steps across ticks ([`Runner::correct_order`]). A handoff
    /// of an account this runner does not run is not its to resolve.
    #[allow(clippy::too_many_arguments)]
    fn human_orders(
        &mut self,
        host: &HostService,
        reads: &[AccountRead],
        views: &[TruthView],
        at: Pit4,
        decides: bool,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<()> {
        use stock_runtime::human::HumanHandoff;
        let (handoffs, waits) = match host
            .unresolved_order_handoffs()
            .and_then(|handoffs| Ok((handoffs, host.human_handoff_waits()?)))
        {
            Ok(read) => read,
            Err(error) => {
                report.refuse("human_orders", "HUMAN_HANDOFFS_NOT_READ", &error);
                return Ok(());
            }
        };
        let now_ns = at.decision_at_ns();
        // The active HUMAN_MANUAL's version, as `place_entry` reads it: the lot an expired
        // entry names is the one its placing would have opened.
        let version = self
            .active
            .members
            .get(super::human::HUMAN_MANUAL)
            .filter(|member| member.runtime_state == stock_strategy::ir::RuntimeState::Active)
            .map(|member| member.verified.compiled.frozen.ir.identity.version.clone())
            .unwrap_or_default();
        // The instruments of the person's entries and adds, by their account's market: what the
        // tick leaves unplaced the HOT demand claims ([`Runner::human_claims`]).
        let pending: Vec<(String, String, MarketId)> = handoffs
            .iter()
            .filter_map(|handoff| {
                let instrument = match handoff {
                    HumanHandoff::Entry { instrument_id, .. } => instrument_id.as_str(),
                    HumanHandoff::Add { position, .. } => position.instrument_id.as_str(),
                    HumanHandoff::Modify { order, .. }
                        if order.side == stock_runtime::human::HumanSide::Buy =>
                    {
                        order.instrument_id.as_str()
                    }
                    _ => return None,
                };
                let read = reads
                    .iter()
                    .find(|read| read.key.account_id() == handoff.account().as_str())?;
                Some((
                    handoff.command_id().as_str().to_owned(),
                    instrument.to_owned(),
                    read.key.market(),
                ))
            })
            .collect();
        for handoff in handoffs {
            let Some(read) = reads
                .iter()
                .find(|read| read.key.account_id() == handoff.account().as_str())
            else {
                continue;
            };
            let account = read.key.account_id().to_owned();
            // §9-5 (8th audit I1-A): an earlier order may have placed an entry, a frame
            // management did not send — its calls for this one take the room it left.
            self.state_live_room(host, gathered)?;
            let expired = |command: &str, position_id: String| HumanResolution {
                command_id: command.to_owned(),
                position_id,
                resolution: HumanResolutionKind::Expiry,
                cause: command.to_owned(),
                code: None,
            };
            match &handoff {
                HumanHandoff::Entry {
                    command_id,
                    instrument_id,
                    expires_at_ns,
                    ..
                } => {
                    let waited = waits.get(command_id.as_str());
                    if now_ns > *expires_at_ns {
                        let position_id = super::human::entry_position(
                            &account,
                            instrument_id,
                            &version,
                            command_id.as_str(),
                            now_ns,
                        );
                        gathered
                            .human
                            .push(timed_out(command_id.as_str(), position_id, waited));
                    } else if decides {
                        let placing =
                            self.place_entry(host, read, &handoff, views, at, gathered, report)?;
                        placed(gathered, command_id.as_str(), waited, placing);
                    }
                }
                // A person's add (U5d): placed as an entry is, under the same brakes.
                HumanHandoff::Add {
                    command_id,
                    position,
                    expires_at_ns,
                    ..
                } => {
                    let waited = waits.get(command_id.as_str());
                    if now_ns > *expires_at_ns {
                        gathered.human.push(timed_out(
                            command_id.as_str(),
                            position.position_id.clone(),
                            waited,
                        ));
                    } else if decides {
                        let placing =
                            self.place_add(host, reads, read, &handoff, at, gathered, report)?;
                        placed(gathered, command_id.as_str(), waited, placing);
                    }
                }
                // A person's stop raise (U8): a brake — applied on any tick, its TTL permitting.
                HumanHandoff::StopRaise {
                    command_id,
                    position,
                    stop,
                    expires_at_ns,
                    ..
                } => {
                    let resolution = if now_ns > *expires_at_ns {
                        timed_out(command_id.as_str(), position.position_id.clone(), None)
                    } else {
                        self.raise_stop(
                            host,
                            reads,
                            read,
                            (command_id.as_str(), &position.position_id, *stop),
                            at,
                            gathered,
                            report,
                        )?
                    };
                    gathered.human.push(resolution);
                }
                // A person's take-profit line (audit #5 HIGH-2): risk-reducing — applied on any
                // tick, its TTL permitting.
                HumanHandoff::TpLine {
                    command_id,
                    position,
                    line,
                    expires_at_ns,
                    ..
                } => {
                    let resolution = if now_ns > *expires_at_ns {
                        timed_out(command_id.as_str(), position.position_id.clone(), None)
                    } else {
                        self.apply_tp_line(
                            (command_id.as_str(), &position.position_id, *line),
                            at,
                            gathered,
                            report,
                        )
                    };
                    gathered.human.push(resolution);
                }
                // A person's ticket lines (owner ticket design 2026-10-19): a brake on the lot —
                // applied on any tick, its TTL permitting, whole or not at all.
                HumanHandoff::LotLines {
                    command_id,
                    position,
                    expires_at_ns,
                    ..
                } => {
                    let resolution = if now_ns > *expires_at_ns {
                        timed_out(command_id.as_str(), position.position_id.clone(), None)
                    } else {
                        self.apply_lot_lines(host, reads, read, &handoff, at, gathered, report)?
                    };
                    gathered.human.push(resolution);
                }
                // A person's cancel (U8): asked on any tick, its TTL permitting.
                HumanHandoff::Cancel {
                    command_id,
                    order,
                    expires_at_ns,
                    ..
                } => {
                    let resolution = if now_ns > *expires_at_ns {
                        expired(command_id.as_str(), order.position_id.clone())
                    } else {
                        self.cancel_order(command_id.as_str(), order, at, gathered, report)
                    };
                    gathered.human.push(resolution);
                }
                // A person's correction (U8): its own steps across ticks.
                HumanHandoff::Modify { command_id, .. } => {
                    let waited = waits.get(command_id.as_str());
                    if let Some(placing) = self.correct_order(
                        host, reads, read, &handoff, views, at, decides, waited, gathered, report,
                    )? {
                        placed(gathered, command_id.as_str(), waited, placing);
                    }
                }
                _ => {}
            }
        }
        let resolved: BTreeSet<&str> = gathered
            .human
            .iter()
            .map(|resolution| resolution.command_id.as_str())
            .collect();
        self.human_claims = pending
            .into_iter()
            .filter(|(command, ..)| !resolved.contains(command.as_str()))
            .map(|(_, instrument, market)| (instrument, market))
            .collect();
        Ok(())
    }

    /// A person's `ORDER_CANCEL` of `order` on `account` (§9-3 U8, lead 6e 10-15): its cancel asked
    /// of management ([`super::manage::ManageRuntime::on_human_cancel`]) — `ISSUED`
    /// `HUMAN_CANCEL_SENT`, the order its cause, once management takes it (it goes at the end of
    /// the call, or when the account's frames are no longer held, g4l), or when the system's own
    /// cancel already withdraws the order; `REFUSED` `HUMAN_ORDER_ENDED` for an order that ended
    /// first (its state), one another person's command cancels or corrects
    /// (`CANCEL_PENDING: …`), one management holds no record of (`ORDER_UNKNOWN: …`). What the
    /// venue then does — cancelled, filled first, a refusal asked again — is the order's own
    /// record.
    fn cancel_order(
        &mut self,
        command_id: &str,
        order: &stock_runtime::human::OrderControl,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> HumanResolution {
        use super::human::{HUMAN_CANCEL_SENT, HUMAN_ORDER_ENDED, HUMAN_ORDER_UNPLACEABLE};
        use super::manage::HumanCancelOutcome;
        let resolution =
            |resolution: HumanResolutionKind, cause: String, code: &str| HumanResolution {
                command_id: command_id.to_owned(),
                position_id: order.position_id.clone(),
                resolution,
                cause,
                code: Some(code.to_owned()),
            };
        let mut seq = self.seq;
        let (batch, outcome) =
            match self
                .manage
                .on_human_cancel(command_id, &order.intent_id, false, &mut seq, at)
            {
                Ok(decided) => decided,
                Err(error) => {
                    return resolution(
                        HumanResolutionKind::Refused,
                        format!("{}: {error}", error.code()),
                        HUMAN_ORDER_UNPLACEABLE,
                    );
                }
            };
        self.seq = seq;
        self.absorb(batch, at, gathered, report);
        let ended =
            |cause: String| resolution(HumanResolutionKind::Refused, cause, HUMAN_ORDER_ENDED);
        match outcome {
            HumanCancelOutcome::Asked | HumanCancelOutcome::Withdrawing { .. } => resolution(
                HumanResolutionKind::Issued,
                order.intent_id.clone(),
                HUMAN_CANCEL_SENT,
            ),
            HumanCancelOutcome::Ended { state } => ended(state.code().to_owned()),
            HumanCancelOutcome::Busy { by } => ended(format!(
                "CANCEL_PENDING: {by} cancels or corrects this order"
            )),
            HumanCancelOutcome::Unknown => ended(format!(
                "ORDER_UNKNOWN: management holds no order {}",
                order.intent_id
            )),
        }
    }

    /// A person's `ORDER_MODIFY` (§9-3 U8, lead 6e 10-15), its steps across ticks — what this tick
    /// makes of it, `None` when nothing yet:
    ///
    /// * Its cancel not asked yet: past its TTL `EXPIRY` ([`timed_out`]); else the order's cancel
    ///   asked of management under [`super::manage::CancelReason::HumanModify`], marked as this
    ///   command's ([`super::manage::ManageRuntime::on_human_cancel`]) — from then the TTL no
    ///   longer ends it. `REFUSED` `HUMAN_ORDER_ENDED` instead for an order that ended first (its
    ///   state), one the system already withdraws (`<REASON>: the system withdraws the order`: a
    ///   correction never puts back what the system pulled), one another person's command
    ///   cancels or corrects (`CANCEL_PENDING: …`), or a buy no person's entry or add placed and
    ///   an order no record holds (`ORDER_UNKNOWN: …`) — nothing is cancelled for a replacement
    ///   that could not be formed. A buy's correction meets the account's brakes first
    ///   ([`human_brake`]): one a person must lift — a kill, a pause, a drain, `LIVE_OFF` — refuses
    ///   it with its code, the order standing; one that clears by itself holds the cancel back,
    ///   its wait stated, its TTL permitting.
    /// * Asked: followed on the order's record in management — the venue refused the cancel,
    ///   `REFUSED` `MODIFY_CANCEL_REFUSED`, the order's intent the cause (it stands, not asked
    ///   again); filled, `FILL` `MODIFY_FILLED_NO_REPLACE`; rejected, or cancelled before its
    ///   cancel went, `REFUSED` `HUMAN_ORDER_ENDED`; cancelled by its cancel, replaced
    ///   ([`Runner::replace_order`]) — a replacement held back past the TTL is refused at once.
    #[allow(clippy::too_many_arguments)]
    fn correct_order(
        &mut self,
        host: &HostService,
        reads: &[AccountRead],
        read: &AccountRead,
        handoff: &stock_runtime::human::HumanHandoff,
        views: &[TruthView],
        at: Pit4,
        decides: bool,
        waited: Option<&HumanWait>,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<Option<Placing>> {
        use super::human::{
            HUMAN_ORDER_ENDED, HUMAN_ORDER_UNPLACEABLE, MODIFY_CANCEL_REFUSED,
            MODIFY_FILLED_NO_REPLACE,
        };
        use super::manage::HumanCancelOutcome;
        use stock_domain::execution::OrderState;
        use stock_runtime::human::{HumanHandoff, HumanSide};
        let HumanHandoff::Modify {
            command_id,
            order,
            expires_at_ns,
            ..
        } = handoff
        else {
            return Err(HostError::Contract(
                "correct_order corrects an ORDER_MODIFY",
            ));
        };
        let now_ns = at.decision_at_ns();
        // A person's correction of their take-profit's touch order moves its line (§9-3).
        if self.manage.is_human_tp(&order.intent_id) {
            return Ok(Some(
                self.move_take_profit(handoff, at, waited, gathered, report)?,
            ));
        }
        let resolved = |resolution: HumanResolutionKind, cause: String, code: &str| {
            Some(Placing::Resolved(HumanResolution {
                command_id: command_id.as_str().to_owned(),
                position_id: order.position_id.clone(),
                resolution,
                cause,
                code: Some(code.to_owned()),
            }))
        };
        let ended =
            |cause: String| resolved(HumanResolutionKind::Refused, cause, HUMAN_ORDER_ENDED);
        let view = self.manage.order_cancel(&order.intent_id);
        let asked = view.as_ref().filter(|view| {
            view.mark
                .as_ref()
                .is_some_and(|mark| mark.command_id == command_id.as_str())
        });
        let Some(view) = asked else {
            if now_ns > *expires_at_ns {
                return Ok(Some(Placing::Resolved(timed_out(
                    command_id.as_str(),
                    order.position_id.clone(),
                    waited,
                ))));
            }
            if order.side == HumanSide::Buy {
                match host.placing_handoff(&order.intent_id) {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        return Ok(ended(format!(
                            "ORDER_UNKNOWN: no person's entry or add placed {}",
                            order.intent_id
                        )));
                    }
                    Err(error) => {
                        report.refuse("human_orders", "HUMAN_ORDER_NOT_READ", &error);
                        return Ok(None);
                    }
                }
                // The account's brakes before anything is cancelled (84 10-15): one a person
                // must lift refuses the correction, the order standing; one that clears by
                // itself holds its cancel back, its TTL permitting.
                if let Some((block, waits)) = human_brake(read, &order.instrument_id, now_ns) {
                    return Ok(Some(if waits {
                        Placing::Waits(block)
                    } else {
                        Placing::Resolved(HumanResolution {
                            command_id: command_id.as_str().to_owned(),
                            position_id: order.position_id.clone(),
                            resolution: HumanResolutionKind::Refused,
                            cause: block.cause,
                            code: Some(block.code.to_owned()),
                        })
                    }));
                }
            }
            let mut seq = self.seq;
            let (batch, outcome) = match self.manage.on_human_cancel(
                command_id.as_str(),
                &order.intent_id,
                true,
                &mut seq,
                at,
            ) {
                Ok(decided) => decided,
                Err(error) => {
                    return Ok(resolved(
                        HumanResolutionKind::Refused,
                        format!("{}: {error}", error.code()),
                        HUMAN_ORDER_UNPLACEABLE,
                    ));
                }
            };
            self.seq = seq;
            self.absorb(batch, at, gathered, report);
            return Ok(match outcome {
                HumanCancelOutcome::Asked => None,
                HumanCancelOutcome::Withdrawing { reason } => {
                    ended(format!("{reason}: the system withdraws the order"))
                }
                HumanCancelOutcome::Busy { by } => ended(format!(
                    "CANCEL_PENDING: {by} cancels or corrects this order"
                )),
                HumanCancelOutcome::Ended { state } => ended(state.code().to_owned()),
                HumanCancelOutcome::Unknown => ended(format!(
                    "ORDER_UNKNOWN: management holds no order {}",
                    order.intent_id
                )),
            });
        };
        if view.mark.as_ref().is_some_and(|mark| mark.refused) {
            return Ok(resolved(
                HumanResolutionKind::Refused,
                order.intent_id.clone(),
                MODIFY_CANCEL_REFUSED,
            ));
        }
        // The system's own reason to withdraw the order came after the person's cancel (audit #5
        // MED-1): what the system withdraws stays withdrawn.
        if view.state == Some(OrderState::Cancelled)
            && let Some(system) = view.mark.as_ref().and_then(|mark| mark.system)
        {
            return Ok(ended(format!(
                "{}: the system withdraws the order",
                system.code()
            )));
        }
        match view.state {
            Some(OrderState::Filled) => Ok(resolved(
                HumanResolutionKind::Fill,
                order.intent_id.clone(),
                MODIFY_FILLED_NO_REPLACE,
            )),
            Some(OrderState::Rejected) => Ok(ended(OrderState::Rejected.code().to_owned())),
            Some(OrderState::Cancelled) if !view.sent => Ok(ended(format!(
                "{}: the order ended before its cancel went",
                OrderState::Cancelled.code()
            ))),
            Some(OrderState::Cancelled) => {
                let placing = self.replace_order(
                    host, reads, read, handoff, views, at, decides, gathered, report,
                )?;
                // A cancel acknowledged past the correction's TTL leaves its replacement no time to
                // wait (lead 6e 10-15).
                Ok(placing.map(|placing| match placing {
                    Placing::Waits(refusal) if now_ns > *expires_at_ns => {
                        Placing::Resolved(HumanResolution {
                            command_id: command_id.as_str().to_owned(),
                            position_id: order.position_id.clone(),
                            resolution: HumanResolutionKind::Refused,
                            cause: refusal.cause,
                            code: Some(refusal.code.to_owned()),
                        })
                    }
                    placing => placing,
                }))
            }
            _ => Ok(None),
        }
    }

    /// A person's `ORDER_MODIFY` of their take-profit's touch order (§9-3; audit #5 HIGH-2): its
    /// line moved to the correction's limit price
    /// ([`super::manage::ManageRuntime::on_human_tp_line`]) on any tick, its TTL permitting —
    /// `APPLIED` `HUMAN_TP_MOVED`, cause `<from>-><to>`; the touch order's cancel follows as
    /// management's own step and the new line is watched — or left as it was, `REFUSED`
    /// `HUMAN_ORDER_UNPLACEABLE` with management's code and what exactly.
    fn move_take_profit(
        &mut self,
        handoff: &stock_runtime::human::HumanHandoff,
        at: Pit4,
        waited: Option<&HumanWait>,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<Placing> {
        use super::human::{HUMAN_ORDER_UNPLACEABLE, HUMAN_TP_MOVED};
        use super::manage::TpLineOutcome;
        let stock_runtime::human::HumanHandoff::Modify {
            command_id,
            order,
            limit_price,
            expires_at_ns,
            ..
        } = handoff
        else {
            return Err(HostError::Contract(
                "move_take_profit moves an ORDER_MODIFY's take-profit",
            ));
        };
        if at.decision_at_ns() > *expires_at_ns {
            return Ok(Placing::Resolved(timed_out(
                command_id.as_str(),
                order.position_id.clone(),
                waited,
            )));
        }
        let resolved = |resolution: HumanResolutionKind, cause: String, code: &str| {
            Placing::Resolved(HumanResolution {
                command_id: command_id.as_str().to_owned(),
                position_id: order.position_id.clone(),
                resolution,
                cause,
                code: Some(code.to_owned()),
            })
        };
        let line = limit_price.map(|line| Price::new(line.raw(), line.scale()));
        let Some(Ok(line)) = line else {
            return Ok(resolved(
                HumanResolutionKind::Refused,
                "TP_LINE: a take-profit's correction states its new limit price".to_owned(),
                HUMAN_ORDER_UNPLACEABLE,
            ));
        };
        let mut seq = self.seq;
        Ok(
            match self
                .manage
                .on_human_tp_move(&order.position_id, line, &mut seq, at)
            {
                Ok((batch, outcome)) => {
                    self.seq = seq;
                    self.absorb(batch, at, gathered, report);
                    match outcome {
                        TpLineOutcome::Moved { from, to } => resolved(
                            HumanResolutionKind::Applied,
                            format!("{}->{}", from.raw(), to.raw()),
                            HUMAN_TP_MOVED,
                        ),
                        TpLineOutcome::Set { to } => resolved(
                            HumanResolutionKind::Applied,
                            format!("->{}", to.raw()),
                            HUMAN_TP_MOVED,
                        ),
                        TpLineOutcome::Retired { from } => resolved(
                            HumanResolutionKind::Applied,
                            format!("{}->", from.raw()),
                            HUMAN_TP_MOVED,
                        ),
                        TpLineOutcome::Refused { code, detail } => resolved(
                            HumanResolutionKind::Refused,
                            format!("{code}: {detail}"),
                            HUMAN_ORDER_UNPLACEABLE,
                        ),
                    }
                }
                Err(error) => resolved(
                    HumanResolutionKind::Refused,
                    format!("{}: {error}", error.code()),
                    HUMAN_ORDER_UNPLACEABLE,
                ),
            },
        )
    }

    /// The replacement of a person's corrected order once its cancel was acknowledged (§9-3 U8,
    /// lead 6e 10-15): the new total less what filled meanwhile (none above zero: `FILL`
    /// `MODIFY_FILLED_NO_REPLACE`), at the new limit or the one placed, for the time in force it
    /// was placed with, decided now and judged as a new order is, with the correction's own
    /// `confirm_high_value`, never the original's. An entry's remainder is a new lot under the
    /// original command's candidate and terms — stop line, take-profit, playbook — and the
    /// correction's own expiry
    /// ([`Runner::place_entry`]); an add's, a rung of the same lot ([`Runner::place_add`]) — both
    /// on a deciding tick only; a sell's, a person's protective sell of the lot
    /// ([`super::manage::ManageRuntime::on_protect`]) on any: `ISSUED` with the sell that answers
    /// it, a wait while management holds it, `FILL` when the lot had no share left. Stated as
    /// [`replaced`] states it.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn replace_order(
        &mut self,
        host: &HostService,
        reads: &[AccountRead],
        read: &AccountRead,
        handoff: &stock_runtime::human::HumanHandoff,
        views: &[TruthView],
        at: Pit4,
        decides: bool,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<Option<Placing>> {
        use super::human::{
            self, HUMAN_ORDER_UNPLACEABLE, HumanRefusal, MODIFY_FILLED_NO_REPLACE,
            MODIFY_REPLACE_REFUSED, MODIFY_REPLACED,
        };
        use super::manage::{HumanSell, ProtectRequest};
        use stock_runtime::human::{HumanHandoff, HumanOrder, HumanOrderType, HumanSide};
        let HumanHandoff::Modify {
            command_id,
            account,
            order,
            quantity,
            limit_price,
            confirm_high_value,
            expires_at_ns,
        } = handoff
        else {
            return Err(HostError::Contract(
                "replace_order replaces an ORDER_MODIFY's order",
            ));
        };
        let now_ns = at.decision_at_ns();
        let resolution = |resolution: HumanResolutionKind, cause: String, code: &str| {
            Placing::Resolved(HumanResolution {
                command_id: command_id.as_str().to_owned(),
                position_id: order.position_id.clone(),
                resolution,
                cause,
                code: Some(code.to_owned()),
            })
        };
        let refused = |cause: String| {
            Some(resolution(
                HumanResolutionKind::Refused,
                format!("{HUMAN_ORDER_UNPLACEABLE}: {cause}"),
                MODIFY_REPLACE_REFUSED,
            ))
        };
        // A buy is placed on a deciding tick, as every entry and add is; a sell on any.
        if order.side == HumanSide::Buy && !decides {
            return Ok(None);
        }
        let row = match host.human_order(&order.intent_id) {
            Ok(Some(row)) => row,
            Ok(None) => {
                return Ok(refused(format!(
                    "ORDER_UNKNOWN: the runtime holds no order {}",
                    order.intent_id
                )));
            }
            Err(error) => {
                report.refuse("human_orders", "HUMAN_ORDER_NOT_READ", &error);
                return Ok(None);
            }
        };
        // The new total less what filled while the cancel was on its way.
        let total = quantity.unwrap_or(order.quantity);
        if total.scale() != row.order.filled.scale() {
            return Ok(refused(format!(
                "QUANTITY_SCALE: the total is at scale {}, the fills at {}",
                total.scale(),
                row.order.filled.scale()
            )));
        }
        let left = total.raw().saturating_sub(row.order.filled.raw());
        if left <= 0 {
            return Ok(Some(resolution(
                HumanResolutionKind::Fill,
                order.intent_id.clone(),
                MODIFY_FILLED_NO_REPLACE,
            )));
        }
        let Ok(left) = Fixed::new(left, total.scale()) else {
            return Ok(refused("QUANTITY: the remainder is no quantity".to_owned()));
        };
        let limit = limit_price.or(order.limit_price);
        if order.side == HumanSide::Sell {
            let price = |fixed: Fixed| Price::new(fixed.raw(), fixed.scale());
            let (Ok(shares), Ok(limit)) = (
                Qty::new(left.raw(), left.scale()),
                limit.map(price).transpose(),
            ) else {
                return Ok(refused(
                    "PRICE_SCALE: the replacement's amounts are no price or quantity".to_owned(),
                ));
            };
            let request = ProtectRequest {
                command_id: command_id.as_str().to_owned(),
                position_id: order.position_id.clone(),
                quantity: shares,
                expires_at_ns: now_ns.max(*expires_at_ns),
                sell: Some(HumanSell {
                    limit,
                    tif: row.tif,
                }),
            };
            let gates = self.gates(host, reads, now_ns)?;
            let market = read.key.market();
            let session = self
                .composition
                .boot
                .calendar(market)
                .session_state(now_ns)
                .ok();
            let mut seq = self.seq;
            match self.manage.on_protect(
                &request,
                session,
                self.composition.boot.calendar(market),
                &gates,
                &mut seq,
                at,
            ) {
                Ok(batch) => {
                    self.seq = seq;
                    self.absorb(batch, at, gathered, report);
                }
                Err(error) => return Ok(refused(format!("{}: {error}", error.code()))),
            }
            return Ok(Some(
                match self
                    .manage
                    .protect_answer(&order.position_id, command_id.as_str())
                {
                    Some("") => resolution(
                        HumanResolutionKind::Fill,
                        order.intent_id.clone(),
                        MODIFY_FILLED_NO_REPLACE,
                    ),
                    Some(intent) => resolution(
                        HumanResolutionKind::Issued,
                        intent.to_owned(),
                        MODIFY_REPLACED,
                    ),
                    None => Placing::Waits(HumanRefusal::new(
                        MODIFY_REPLACE_REFUSED,
                        format!(
                            "{HUMAN_ORDER_UNPLACEABLE}: SELL_HELD: management holds the \
                             replacement sell; the lot's hold names why"
                        ),
                    )),
                },
            ));
        }
        let Some(tif) = human::human_tif(row.tif) else {
            return Ok(refused(format!(
                "TIF_NOT_FOR_MARKET: {} is no time in force of a person's order",
                row.tif.code()
            )));
        };
        let priced = HumanOrder {
            order_type: if limit.is_some() {
                HumanOrderType::Limit
            } else {
                HumanOrderType::Market
            },
            limit_price: limit,
            tif,
        };
        let placing = match host.placing_handoff(&order.intent_id) {
            Ok(Some(HumanHandoff::Entry {
                command_id: original,
                account: entry_account,
                instrument_id,
                stop_line,
                tp_line,
                legs,
                stop_lines,
                tp_lines,
                invalidation,
                playbook,
                ..
            })) => {
                // The remainder of an entry that partly filled is a new lot beside the original
                // (audit #5 MED-1): never while the original is leaving — a correction never
                // re-buys what the system sells or is about to.
                if row.order.filled.raw() > 0
                    && let Some(why) = self.manage.lot_leaving(&order.position_id)
                {
                    return Ok(refused(format!(
                        "{why}: {} is leaving; its remainder is not bought again",
                        order.position_id
                    )));
                }
                // Owner ticket design 2026-10-19: the ticket's later legs ride on a replacement of
                // an entry nothing of which filled (the lot it opened closes with its cancel), and
                // its lines are fitted to the replacement's shares.
                let refit = stock_runtime::human::refit_entry(
                    left,
                    limit,
                    row.order.filled.raw() == 0,
                    &legs,
                    stop_line,
                    &stop_lines,
                    &tp_lines,
                );
                let entry = HumanHandoff::Entry {
                    command_id: original,
                    account: entry_account,
                    instrument_id,
                    quantity: left,
                    order: priced,
                    stop_line: refit.stop_line,
                    tp_line,
                    legs: refit.legs,
                    stop_lines: refit.stop_lines,
                    tp_lines: refit.tp_lines,
                    invalidation,
                    playbook,
                    confirm_high_value: *confirm_high_value,
                    // The correction's own expiry (audit #5 LOW-1): the original NEW_ENTRY's may
                    // have passed — its scenario would be born expired.
                    expires_at_ns: *expires_at_ns,
                };
                self.place_entry(host, read, &entry, views, at, gathered, report)?
            }
            Ok(Some(HumanHandoff::Add { position, .. })) => {
                // A correction replaces the order it names alone: an add's later legs went into
                // the lot's books when it was placed.
                let add = HumanHandoff::Add {
                    command_id: command_id.clone(),
                    account: account.clone(),
                    position,
                    quantity: left,
                    order: priced,
                    legs: Vec::new(),
                    confirm_high_value: *confirm_high_value,
                    expires_at_ns: *expires_at_ns,
                };
                self.place_add(host, reads, read, &add, at, gathered, report)?
            }
            Ok(_) => {
                return Ok(refused(format!(
                    "ORDER_UNKNOWN: no person's entry or add placed {}",
                    order.intent_id
                )));
            }
            Err(error) => {
                report.refuse("human_orders", "HUMAN_ORDER_NOT_READ", &error);
                return Ok(None);
            }
        };
        Ok(Some(replaced(
            placing,
            command_id.as_str(),
            &order.position_id,
        )))
    }

    /// A person's `NEW_ENTRY` placed on `read`'s account (§9-3): `ISSUED` with its lot opened
    /// in management and its plan, links and frames gathered; `REFUSED` with the code and the
    /// cause — the account's brakes ([`human_brake`]), no active
    /// `HUMAN_MANUAL`, the order the person asked not formable ([`super::human::entry`]: the
    /// instrument, the time in force, the quote, the stop line, a playbook's `X` from the zone
    /// the host holds of the instrument), the cash the account has free
    /// after the tick's earlier buys, a live account's declared caps, or the lot's opening
    /// refused. A brake that needs a person refuses at once — `LIVE_OFF`, a kill or a scoped
    /// kill, a pause, a drain; one that clears by itself holds it back, its TTL permitting
    /// ([`Placing::Waits`], lead 6e 10-15) — the clock blocking new risk, the account's new
    /// risk not ready otherwise (its broker cash, its tradable list, the instrument's broker
    /// truth not fresh), a market buy's usable ask, its link taking no frame this tick. A `LIMIT`
    /// outside the session's known daily limits is refused ([`super::human::limit_in_band`]).
    #[allow(clippy::too_many_arguments)]
    fn place_entry(
        &mut self,
        host: &HostService,
        read: &AccountRead,
        handoff: &stock_runtime::human::HumanHandoff,
        views: &[TruthView],
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<Placing> {
        use super::human::{
            self, CASH_SHORT, EntryAsk, EntryTerms, HUMAN_MANUAL, HUMAN_ORDER_ISSUED,
            HUMAN_ORDER_UNPLACEABLE, HUMAN_PACKAGE_NOT_ACTIVE, HUMAN_QUOTE_UNUSABLE, HumanRefusal,
            OUTBOX_BACKPRESSURE, QUOTE_ABSENT,
        };
        use stock_strategy::ir::RuntimeState;
        let stock_runtime::human::HumanHandoff::Entry {
            command_id,
            instrument_id,
            quantity,
            order,
            stop_line,
            tp_line,
            legs,
            stop_lines,
            tp_lines,
            invalidation,
            playbook,
            confirm_high_value,
            expires_at_ns,
            ..
        } = handoff
        else {
            return Err(HostError::Contract("place_entry places a NEW_ENTRY"));
        };
        let now_ns = at.decision_at_ns();
        let account = read.key.account_id().to_owned();
        let market = read.key.market();
        let package = self
            .active
            .members
            .get(HUMAN_MANUAL)
            .filter(|member| member.runtime_state == RuntimeState::Active)
            .map(|member| member.verified.compiled.clone());
        let version = package
            .as_ref()
            .map(|package| package.frozen.ir.identity.version.clone())
            .unwrap_or_default();
        let position_id = human::entry_position(
            &account,
            instrument_id,
            &version,
            command_id.as_str(),
            now_ns,
        );
        let refused = |refusal: HumanRefusal| {
            Placing::Resolved(HumanResolution {
                command_id: command_id.as_str().to_owned(),
                position_id: position_id.clone(),
                resolution: HumanResolutionKind::Refused,
                cause: refusal.cause,
                code: Some(refusal.code.to_owned()),
            })
        };
        if let Some((block, waits)) = human_brake(read, instrument_id, now_ns) {
            return Ok(if waits {
                Placing::Waits(block)
            } else {
                refused(block)
            });
        }
        let Some(package) = package else {
            return Ok(refused(HumanRefusal::new(
                HUMAN_ORDER_UNPLACEABLE,
                HUMAN_PACKAGE_NOT_ACTIVE,
            )));
        };
        let unplaceable = |why: String| HumanRefusal::new(HUMAN_ORDER_UNPLACEABLE, why);
        let Ok(instrument) = InstrumentId::new(instrument_id.clone()) else {
            return Ok(refused(unplaceable(format!(
                "INSTRUMENT_NOT_OF_ACCOUNT: {instrument_id} is no instrument id"
            ))));
        };
        let price = |fixed: Fixed| Price::new(fixed.raw(), fixed.scale());
        let (Ok(qty), Ok(stop), Ok(limit)) = (
            Qty::new(quantity.raw(), quantity.scale()),
            price(*stop_line),
            order.limit_price.map(price).transpose(),
        ) else {
            return Ok(refused(unplaceable(
                "PRICE_SCALE: the order's amounts are no price or quantity".to_owned(),
            )));
        };
        let Ok(tp_line) = tp_line.map(price).transpose() else {
            return Ok(refused(unplaceable(
                "PRICE_SCALE: the take-profit line is no price".to_owned(),
            )));
        };
        let Ok(invalidation) = invalidation.map(price).transpose() else {
            return Ok(refused(unplaceable(
                "PRICE_SCALE: the invalidation line is no price".to_owned(),
            )));
        };
        // A market buy's reservation: the best ask the gates read. A `LIMIT` buy reserves on
        // its limit and reads none.
        let ask = if limit.is_some() {
            Err(QUOTE_ABSENT)
        } else {
            self.human_ask(read, instrument_id, now_ns, report)
        };
        // A market buy with no usable ask waits for one, its TTL permitting (lead 6e 10-15), as
        // an add does: the HOT demand claims the instrument, so the socket's book comes.
        if limit.is_none()
            && let Err(cause) = ask
        {
            return Ok(Placing::Waits(HumanRefusal::new(
                HUMAN_QUOTE_UNUSABLE,
                cause,
            )));
        }
        // The cash the account has free after the tick's earlier buys (`spent`).
        let view = spent(&spent(&read.view, &gathered.exits)?, &gathered.entries)?;
        let decided = views.iter().find(|view| view.instrument == *instrument_id);
        let facts = [EventId::new(format!("human:{command_id}"))
            .map_err(|_| HostError::Contract("a person's command names no event"))?];
        let ask_of = EntryAsk {
            command_id: command_id.as_str(),
            instrument: &instrument,
            quantity: qty,
            limit,
            tif: human::time_in_force(order.tif),
            stop_line: stop,
            tp_line,
            legs,
            stop_lines,
            tp_lines,
            invalidation,
            playbook: *playbook,
            confirm_high_value: *confirm_high_value,
            expires_at_ns: *expires_at_ns,
        };
        let terms = EntryTerms {
            package: &package,
            account: &read.key,
            // The person names the instrument: the views' market, else the deployment's
            // declared one (an instrument no view has shown since the boot is still theirs).
            instrument_market: self
                .markets
                .get(instrument_id)
                .or_else(|| self.declared_markets.get(instrument_id))
                .copied(),
            mode: read.mode,
            fees: &read.policy.fees,
            account_revision: view.account_revision,
            money_scale: view.scale,
            ask,
            price_band: self.price_band(market, instrument_id, now_ns).ok(),
            band: host.playbook_band(instrument_id),
            fact_ids: &facts,
            read_digest: command_id.as_str(),
            decided_at_ns: now_ns,
            delivery_seq: decided.map_or(0, |view| view.delivery_seq),
        };
        // §9-3 (audit #5 HIGH-2): a person's sell resting on the pair — theirs, never cancelled
        // for the buy — makes the entry wait, its TTL permitting (Toss refuses a buy beside it).
        if let Some(resting) = self.manage.human_sell_resting(&read.key, instrument_id) {
            return Ok(Placing::Waits(HumanRefusal::new(
                super::human::HUMAN_ORDER_BLOCKED,
                format!(
                    "HUMAN_SELL_RESTING: a person's sell {resting} of {instrument_id} rests: the \
                     entry goes once it ends"
                ),
            )));
        }
        let (entry, cursor) = match human::entry(&ask_of, &terms, self.seq) {
            Ok(entry) => entry,
            Err(refusal) => return Ok(refused(refusal)),
        };
        // `AGENTS.md` §2's line on a held pair (owner 10-15, audit #5 MED-2): a person's second
        // entry — or an entry's remainder — buys above every held lot's stop, never into one's
        // armed breach; below the average is theirs to choose. Each stop is read at the lowest
        // price the buy takes (safety audit #7 F4, lead 6e 10-15): a market buy's ask under its
        // ceiling, a `LIMIT`'s limit or — the pair holding a share — the fresh ask under it (a
        // marketable limit fills at the ask). On a held pair a `LIMIT` entry with no fresh ask
        // waits for one, its TTL permitting, as an add does (G3 8th audit A-1 F-B, lead 10-19: a
        // stale ask would let the limit alone pass a buy under a held lot's invalidation); on a
        // pair it does not hold, the limit alone — it never waits for a quote.
        let mut lowest = if entry.reservation.raw() < entry.plan.reservation_price.raw() {
            entry.reservation
        } else {
            entry.plan.reservation_price
        };
        if limit.is_some() && self.manage.pair_holds(&read.key, instrument_id) {
            match self.human_ask(read, instrument_id, now_ns, report) {
                Ok(ask) => {
                    if let Ok(ask) = ask.normalize_to(lowest.scale())
                        && ask.raw() < lowest.raw()
                    {
                        lowest = ask;
                    }
                }
                Err(cause) => {
                    return Ok(Placing::Waits(HumanRefusal::new(
                        HUMAN_QUOTE_UNUSABLE,
                        cause,
                    )));
                }
            }
        }
        // Owner ticket design 2026-10-19: the ticket's lowest leg too, above every held lot's
        // highest stop line.
        let lowest_leg = legs
            .last()
            .map(|leg| price(leg.price))
            .transpose()
            .ok()
            .flatten();
        for buys_at in std::iter::once(lowest).chain(lowest_leg) {
            if let Some((code, why)) =
                self.manage
                    .pair_buy_refusal(&read.key, instrument_id, buys_at)
            {
                return Ok(refused(if code == human::BELOW_INVALIDATION {
                    HumanRefusal::new(human::BELOW_INVALIDATION, why)
                } else {
                    unplaceable(format!("{code}: {why}"))
                }));
            }
        }
        let reserved = i128::from(entry.plan.reservation_price.raw()) * i128::from(qty.raw())
            + i128::from(entry.plan.fee_budget.raw());
        if reserved > i128::from(view.cash_available.raw()) {
            return Ok(refused(unplaceable(format!(
                "{CASH_SHORT}: the order reserves {reserved}, the account has {} free",
                view.cash_available.raw()
            ))));
        }
        // A live account's declared caps (§9-4): the venue's own refusal, stated before the
        // order is sent rather than burned on it.
        if let Some(caps) = read.policy.live_caps.as_ref() {
            let scale = caps.per_order.scale();
            let notional =
                crate::execution::live_caps::notional(entry.plan.reservation_price, qty, scale)
                    .unwrap_or(i128::MAX);
            if notional > i128::from(caps.per_order.raw()) {
                return Ok(refused(unplaceable(format!(
                    "LIVE_ORDER_NOTIONAL_CAP: the order's notional {notional} is above the \
                     account's per-order cap {}",
                    caps.per_order.raw()
                ))));
            }
            let taken: i128 = gathered
                .exits
                .iter()
                .chain(&gathered.entries)
                .filter_map(|plan| {
                    let intent = plan.intents.first()?;
                    (intent.account().account_id() == account
                        && intent.side() == stock_position::Side::Buy)
                        .then(|| {
                            crate::execution::live_caps::notional(
                                intent.limit().unwrap_or(plan.reservation_price),
                                intent.qty(),
                                scale,
                            )
                            .unwrap_or(i128::MAX)
                        })
                })
                .fold(0_i128, i128::saturating_add);
            let left = i128::from(caps.daily_left.raw())
                .saturating_sub(taken)
                .max(0);
            if notional > left {
                return Ok(refused(unplaceable(format!(
                    "LIVE_DAILY_NEW_RISK_CAP: the order's notional {notional} is above what the \
                     account's daily new-risk cap leaves today, {left}"
                ))));
            }
        }
        // A frame on the account's link: none free, the order waits for the next tick.
        // The wait is stated durably (`human_handoff_waits`), not reported every tick.
        if *self.rooms(host, gathered)?.of(&account) == 0 {
            return Ok(Placing::Waits(unplaceable(format!(
                "{OUTBOX_BACKPRESSURE}: the account's link took no frame for the order"
            ))));
        }
        let mut seq = cursor;
        let opened = self.manage.open_entry(
            &EntryOpening {
                plan: &entry.plan,
                draft: &entry.draft,
                atr: decided.and_then(entry_atr),
                starter: entry.starter.as_ref(),
                playbook: entry.playbook,
                take_profit: entry.take_profit,
                ticket: entry.ticket.as_ref(),
                stop: None,
            },
            self.composition.boot.calendar(market),
            &mut seq,
            at,
        );
        let batch = match opened {
            Ok(batch) => batch,
            Err(error) => {
                let cause = if error.code() == "PACKAGE_NOT_LOADED" {
                    HUMAN_PACKAGE_NOT_ACTIVE.to_owned()
                } else {
                    format!("{}: {error}", error.code())
                };
                return Ok(refused(unplaceable(cause)));
            }
        };
        self.seq = seq;
        self.absorb(batch, at, gathered, report);
        let intent = &entry.plan.intents[0];
        let issued = HumanResolution {
            command_id: command_id.as_str().to_owned(),
            position_id: format!(
                "{account}:{}",
                intent
                    .lot_id()
                    .map(|lot| lot.as_str().to_owned())
                    .unwrap_or_default()
            ),
            resolution: HumanResolutionKind::Issued,
            cause: intent.intent_id().as_str().to_owned(),
            code: Some(HUMAN_ORDER_ISSUED.to_owned()),
        };
        gathered.entries.push(entry.plan);
        Ok(Placing::Resolved(issued))
    }

    /// A person's `STOP_RAISE` of a held lot on `read`'s account (§9-3, U8; lead 6e 10-15): the
    /// stop moved by management ([`super::manage::ManageRuntime::on_human_stop_raise`], on the
    /// tick's gates) — `APPLIED` `HUMAN_STOP_RAISED`, cause `<from>-><to>` — or left as it was,
    /// `REFUSED` `HUMAN_STOP_REFUSED` with management's code and what exactly (`STOP_NOT_ABOVE`:
    /// raise-only). A brake: no new-risk gate, no session holds it.
    #[allow(clippy::too_many_arguments)]
    fn raise_stop(
        &mut self,
        host: &HostService,
        reads: &[AccountRead],
        read: &AccountRead,
        (command_id, position_id, stop): (&str, &str, Fixed),
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<HumanResolution> {
        use super::human::{HUMAN_STOP_RAISED, HUMAN_STOP_REFUSED};
        use super::manage::{StopRaiseOutcome, StopRaiseRequest};
        let now_ns = at.decision_at_ns();
        let market = read.key.market();
        let resolved =
            |resolution: HumanResolutionKind, cause: String, code: &str| HumanResolution {
                command_id: command_id.to_owned(),
                position_id: position_id.to_owned(),
                resolution,
                cause,
                code: Some(code.to_owned()),
            };
        let Ok(stop) = Price::new(stop.raw(), stop.scale()) else {
            return Ok(resolved(
                HumanResolutionKind::Refused,
                "PRICE_SCALE: the stop is no price".to_owned(),
                HUMAN_STOP_REFUSED,
            ));
        };
        let gates = self.gates(host, reads, now_ns)?;
        let session = self
            .composition
            .boot
            .calendar(market)
            .session_state(now_ns)
            .ok();
        let request = StopRaiseRequest {
            command_id: command_id.to_owned(),
            position_id: position_id.to_owned(),
            stop,
        };
        let mut seq = self.seq;
        let result = self.manage.on_human_stop_raise(
            &request,
            session,
            self.composition.boot.calendar(market),
            &gates,
            &mut seq,
            at,
        );
        let (batch, outcome) = match result {
            Ok(decided) => decided,
            Err(error) => {
                return Ok(resolved(
                    HumanResolutionKind::Refused,
                    format!("{}: {error}", error.code()),
                    HUMAN_STOP_REFUSED,
                ));
            }
        };
        self.seq = seq;
        self.absorb(batch, at, gathered, report);
        Ok(match outcome {
            StopRaiseOutcome::Raised { from } => resolved(
                HumanResolutionKind::Applied,
                format!(
                    "{}->{}",
                    from.map_or_else(|| "-".to_owned(), |from| from.raw().to_string()),
                    stop.raw()
                ),
                HUMAN_STOP_RAISED,
            ),
            StopRaiseOutcome::Refused { code, detail } => resolved(
                HumanResolutionKind::Refused,
                format!("{code}: {detail}"),
                HUMAN_STOP_REFUSED,
            ),
        })
    }

    /// A person's `LOT_LINES` of a held lot on `read`'s account (owner ticket design 2026-10-19,
    /// lead 10-19): the sections management applies whole or refuses
    /// ([`super::manage::ManageRuntime::on_human_lot_lines`], on the tick's gates) — `APPLIED`
    /// `EXEC_LINES_SET`, cause the lines before and after, or `REFUSED` `EXEC_LINES_REFUSED`,
    /// cause `<code>: <what exactly>`. A brake: no new-risk gate, no session holds it.
    #[allow(clippy::too_many_arguments)]
    fn apply_lot_lines(
        &mut self,
        host: &HostService,
        reads: &[AccountRead],
        read: &AccountRead,
        handoff: &stock_runtime::human::HumanHandoff,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<HumanResolution> {
        use super::manage::{LotLinesOutcome, LotLinesRequest, TicketLine};
        use stock_runtime::human::{HumanHandoff, HumanLine, InvalidationEdit};
        const SET: &str = "EXEC_LINES_SET";
        const REFUSED: &str = "EXEC_LINES_REFUSED";
        let HumanHandoff::LotLines {
            command_id,
            position,
            stop_lines,
            tp_lines,
            invalidation,
            keep_legs,
            ..
        } = handoff
        else {
            return Err(HostError::Contract("apply_lot_lines applies a LOT_LINES"));
        };
        let now_ns = at.decision_at_ns();
        let market = read.key.market();
        let resolved =
            |resolution: HumanResolutionKind, cause: String, code: &str| HumanResolution {
                command_id: command_id.as_str().to_owned(),
                position_id: position.position_id.clone(),
                resolution,
                cause,
                code: Some(code.to_owned()),
            };
        let lines = |lines: &[HumanLine]| -> Vec<TicketLine> {
            lines
                .iter()
                .map(|line| TicketLine {
                    price: line.price,
                    qty: line.qty,
                })
                .collect()
        };
        let request = LotLinesRequest {
            command_id: command_id.as_str().to_owned(),
            position_id: position.position_id.clone(),
            stops: stop_lines.as_deref().map(lines),
            tps: tp_lines.as_deref().map(lines),
            invalidation: invalidation.map(|edit| match edit {
                InvalidationEdit::Set(line) => Some(line),
                InvalidationEdit::Clear => None,
            }),
            keep_legs: keep_legs.as_deref().map(lines),
        };
        let gates = self.gates(host, reads, now_ns)?;
        let session = self
            .composition
            .boot
            .calendar(market)
            .session_state(now_ns)
            .ok();
        let mut seq = self.seq;
        let result = self.manage.on_human_lot_lines(
            &request,
            session,
            self.composition.boot.calendar(market),
            &gates,
            &mut seq,
            at,
        );
        let (batch, outcome) = match result {
            Ok(decided) => decided,
            Err(error) => {
                return Ok(resolved(
                    HumanResolutionKind::Refused,
                    format!("{}: {error}", error.code()),
                    REFUSED,
                ));
            }
        };
        self.seq = seq;
        self.absorb(batch, at, gathered, report);
        Ok(match outcome {
            LotLinesOutcome::Applied { detail } => {
                resolved(HumanResolutionKind::Applied, detail, SET)
            }
            LotLinesOutcome::Refused { code, detail } => resolved(
                HumanResolutionKind::Refused,
                format!("{code}: {detail}"),
                REFUSED,
            ),
        })
    }

    /// A person's `TP_LINE` on a held lot of `account` (§9-3, audit #5 HIGH-2, lead 6e 10-15): the
    /// lot's take-profit line set, moved or retired by management
    /// ([`super::manage::ManageRuntime::on_human_tp_line`]) — `APPLIED` `HUMAN_TP_MOVED`, cause
    /// `<from>-><to>` (`-` for none), or `TP_RETIRED`, cause `<from>->-`; a touch order at the old
    /// line is withdrawn as management's own step — or left as it was, `REFUSED`
    /// `HUMAN_TP_REFUSED` with management's code and what exactly. Risk-reducing: no gate holds
    /// it.
    fn apply_tp_line(
        &mut self,
        (command_id, position_id, line): (&str, &str, Option<Fixed>),
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> HumanResolution {
        use super::human::{HUMAN_TP_MOVED, HUMAN_TP_REFUSED, TP_RETIRED};
        use super::manage::TpLineOutcome;
        let resolved =
            |resolution: HumanResolutionKind, cause: String, code: &str| HumanResolution {
                command_id: command_id.to_owned(),
                position_id: position_id.to_owned(),
                resolution,
                cause,
                code: Some(code.to_owned()),
            };
        let Ok(line) = line
            .map(|line| Price::new(line.raw(), line.scale()))
            .transpose()
        else {
            return resolved(
                HumanResolutionKind::Refused,
                "PRICE_SCALE: the line is no price".to_owned(),
                HUMAN_TP_REFUSED,
            );
        };
        let mut seq = self.seq;
        let (batch, outcome) = match self
            .manage
            .on_human_tp_line(position_id, line, &mut seq, at)
        {
            Ok(decided) => decided,
            Err(error) => {
                return resolved(
                    HumanResolutionKind::Refused,
                    format!("{}: {error}", error.code()),
                    HUMAN_TP_REFUSED,
                );
            }
        };
        self.seq = seq;
        self.absorb(batch, at, gathered, report);
        match outcome {
            TpLineOutcome::Set { to } => resolved(
                HumanResolutionKind::Applied,
                format!("-->{}", to.raw()),
                HUMAN_TP_MOVED,
            ),
            TpLineOutcome::Moved { from, to } => resolved(
                HumanResolutionKind::Applied,
                format!("{}->{}", from.raw(), to.raw()),
                HUMAN_TP_MOVED,
            ),
            TpLineOutcome::Retired { from } => resolved(
                HumanResolutionKind::Applied,
                format!("{}->-", from.raw()),
                TP_RETIRED,
            ),
            TpLineOutcome::Refused { code, detail } => resolved(
                HumanResolutionKind::Refused,
                format!("{code}: {detail}"),
                HUMAN_TP_REFUSED,
            ),
        }
    }

    /// The quote of `instrument` on `read`'s account a person's order is judged on: the gates'
    /// usable one (`quote_state`), or why there is none (`QUOTE_ABSENT`, `QUOTE_UNUSABLE`; a quote
    /// that could not be read is reported and unusable).
    fn human_quote(
        &mut self,
        read: &AccountRead,
        instrument: &str,
        now_ns: i64,
        report: &mut TickReport,
    ) -> std::result::Result<PreflightQuote, &'static str> {
        use super::human::{QUOTE_ABSENT, QUOTE_UNUSABLE};
        match self.quotes.quote(read.key.market(), instrument, now_ns) {
            Ok(quote) => match (
                quote_state(quote, now_ns, read.policy.quote_max_age_ns),
                quote,
            ) {
                (QuoteState::Usable, Some(quote)) => Ok(quote),
                (QuoteState::Unusable, _) => Err(QUOTE_UNUSABLE),
                _ => Err(QUOTE_ABSENT),
            },
            Err(error) => {
                report.refuse("human_orders", "QUOTE_NOT_READ", &error);
                Err(QUOTE_UNUSABLE)
            }
        }
    }

    /// A person's market buy's reservation on `read`'s account: the best ask of `instrument` the
    /// gates read ([`Runner::human_quote`]), or why there is none.
    fn human_ask(
        &mut self,
        read: &AccountRead,
        instrument: &str,
        now_ns: i64,
        report: &mut TickReport,
    ) -> std::result::Result<Price, &'static str> {
        self.human_quote(read, instrument, now_ns, report)
            .map(PreflightQuote::ask)
    }

    /// A person's `ADD` to a held lot on `read`'s account (§9-3, U5d): the account's brakes as an
    /// entry's ([`human_brake`]: one a person must lift refuses, one that clears by itself holds
    /// it back), the order's own fields (whole shares, the time in force for the market), the
    /// instrument's usable quote — without one it waits (audit #4 MED-1): its bid is the mark
    /// management judges the add in profit on, its ask a market buy's reservation under
    /// `HUMAN_MANUAL`'s cap (the ceiling recorded with it) — the account's link taking a frame
    /// (else it waits), then management's judgement of the lot
    /// ([`super::manage::ManageRuntime::on_human_add`], on the tick's gates with the cash and the
    /// live daily room the tick's earlier buys left): `ISSUED` with the add's intent, or
    /// `REFUSED` `HUMAN_ORDER_UNPLACEABLE` with management's code and what exactly.
    #[allow(clippy::too_many_arguments)]
    fn place_add(
        &mut self,
        host: &HostService,
        reads: &[AccountRead],
        read: &AccountRead,
        handoff: &stock_runtime::human::HumanHandoff,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<Placing> {
        use super::human::{
            self, HUMAN_MANUAL, HUMAN_ORDER_ISSUED, HUMAN_ORDER_UNPLACEABLE,
            HUMAN_PACKAGE_NOT_ACTIVE, HUMAN_QUOTE_UNUSABLE, HumanRefusal, OUTBOX_BACKPRESSURE,
        };
        use super::manage::{HumanAddOutcome, HumanAddRequest};
        use stock_strategy::ir::RuntimeState;
        let stock_runtime::human::HumanHandoff::Add {
            command_id,
            position,
            quantity,
            order,
            legs,
            confirm_high_value,
            ..
        } = handoff
        else {
            return Err(HostError::Contract("place_add places an ADD"));
        };
        let now_ns = at.decision_at_ns();
        let account = read.key.account_id().to_owned();
        let market = read.key.market();
        let instrument = position.instrument_id.as_str();
        let refused = |refusal: HumanRefusal| {
            Placing::Resolved(HumanResolution {
                command_id: command_id.as_str().to_owned(),
                position_id: position.position_id.clone(),
                resolution: HumanResolutionKind::Refused,
                cause: refusal.cause,
                code: Some(refusal.code.to_owned()),
            })
        };
        if let Some((block, waits)) = human_brake(read, instrument, now_ns) {
            return Ok(if waits {
                Placing::Waits(block)
            } else {
                refused(block)
            });
        }
        let unplaceable = |why: String| HumanRefusal::new(HUMAN_ORDER_UNPLACEABLE, why);
        let price = |fixed: Fixed| Price::new(fixed.raw(), fixed.scale());
        let (Ok(qty), Ok(limit)) = (
            Qty::new(quantity.raw(), quantity.scale()),
            order.limit_price.map(price).transpose(),
        ) else {
            return Ok(refused(unplaceable(
                "PRICE_SCALE: the order's amounts are no price or quantity".to_owned(),
            )));
        };
        if qty.scale() != 0 || qty.raw() <= 0 {
            return Ok(refused(unplaceable(
                "QUANTITY: whole shares above zero".to_owned(),
            )));
        }
        let tif = human::time_in_force(order.tif);
        if let Err(refusal) = human::order_tif(tif, market, limit.is_some()) {
            return Ok(refused(refusal));
        }
        // Audit #4 MED-1 (10-15): any add is judged in profit on the instrument's fresh bid
        // (`HumanAddRequest::mark`, `AGENTS.md` §2), a market add priced on its ask: with no usable
        // quote the add waits, its TTL permitting — a quote clears by itself, and the HOT demand
        // claims the instrument meanwhile ([`Runner::human_claims`]).
        let quote = match self.human_quote(read, instrument, now_ns, report) {
            Ok(quote) => quote,
            Err(cause) => {
                return Ok(Placing::Waits(HumanRefusal::new(
                    HUMAN_QUOTE_UNUSABLE,
                    cause,
                )));
            }
        };
        // The session's daily limits, when known (KR): a person's `LIMIT` inside them, a market
        // add's ceiling at most the upper (audit #4 L7, lead 6e 10-15).
        let band = self.price_band(market, instrument, now_ns).ok();
        // A market buy goes as a `LIMIT` at its ceiling (lead 6e X2), as an entry does.
        let (limit, reservation, evidence) = match limit {
            Some(limit) => {
                if let Err(refusal) = human::limit_in_band(limit, band) {
                    return Ok(refused(refusal));
                }
                // A marketable limit takes the ask (safety audit #7 F4): its reservation.
                let ask = quote
                    .ask()
                    .normalize_to(limit.scale())
                    .ok()
                    .filter(|ask| ask.raw() < limit.raw());
                (limit, ask.unwrap_or(limit), Vec::new())
            }
            None => {
                let best = quote.ask();
                let Some(cap) = self
                    .active
                    .members
                    .get(HUMAN_MANUAL)
                    .filter(|member| member.runtime_state == RuntimeState::Active)
                    .map(|member| human::chase_cap_ppm(&member.verified.compiled.frozen.ir))
                else {
                    return Ok(refused(unplaceable(HUMAN_PACKAGE_NOT_ACTIVE.to_owned())));
                };
                let ceiling = match cap.and_then(|cap| {
                    human::market_ceiling_under(market, best, cap, band.map(|band| band.upper))
                        .map(|ceiling| (ceiling, cap))
                }) {
                    Ok(ceiling) => ceiling,
                    Err(refusal) => return Ok(refused(refusal)),
                };
                let numbers = [
                    ("reservation", i128::from(best.raw()), best.scale()),
                    ("chase_cap_ppm", i128::from(ceiling.1), 0),
                ]
                .into_iter()
                .map(|(label, raw, scale)| {
                    stock_runtime::tape::NumericObservation::new(label, raw, scale)
                })
                .collect::<std::result::Result<Vec<_>, _>>();
                let Ok(numbers) = numbers else {
                    return Ok(refused(unplaceable(
                        "TAPE_REFUSED: the market buy's ceiling is not recordable".to_owned(),
                    )));
                };
                (ceiling.0, best, numbers)
            }
        };
        // A frame on the account's link: none free, the add waits for the next tick.
        // The wait is stated durably (`human_handoff_waits`), not reported every tick.
        if *self.rooms(host, gathered)?.of(&account) == 0 {
            return Ok(Placing::Waits(unplaceable(format!(
                "{OUTBOX_BACKPRESSURE}: the account's link took no frame for the order"
            ))));
        }
        // The tick's gates, with the cash and a live account's daily room its earlier buys left.
        let mut gates = self.gates(host, reads, now_ns)?;
        let view = spent(&spent(&read.view, &gathered.exits)?, &gathered.entries)?;
        if let Some(own) = gates.accounts.get_mut(&account) {
            own.cash_available = Some(view.cash_available);
            if let Some(caps) = own.live_caps.as_mut() {
                let taken = live_buys_taken(gathered, &account, caps.per_order.scale());
                let left = i128::from(caps.daily_left.raw())
                    .saturating_sub(taken)
                    .max(0);
                caps.daily_left = Money::new(
                    i64::try_from(left).unwrap_or(i64::MAX),
                    caps.daily_left.scale(),
                )
                .map_err(|_| {
                    HostError::Contract("a live account's daily room is no money value")
                })?;
            }
        }
        let request = HumanAddRequest {
            command_id: command_id.as_str().to_owned(),
            position_id: position.position_id.clone(),
            quantity: qty,
            limit,
            reservation,
            tif,
            confirm_high_value: *confirm_high_value,
            // Owner ticket design 2026-10-19: its later legs, as management lays them.
            legs: legs
                .iter()
                .map(|leg| super::manage::TicketLine {
                    price: leg.price,
                    qty: leg.qty,
                })
                .collect(),
            mark: quote.bid(),
            evidence,
        };
        let session = self
            .composition
            .boot
            .calendar(market)
            .session_state(now_ns)
            .ok();
        let mut seq = self.seq;
        let result = self.manage.on_human_add(
            &request,
            session,
            self.composition.boot.calendar(market),
            &gates,
            &mut seq,
            at,
        );
        let (batch, outcome) = match result {
            Ok(decided) => decided,
            Err(error) => {
                return Ok(refused(unplaceable(format!("{}: {error}", error.code()))));
            }
        };
        self.seq = seq;
        self.absorb(batch, at, gathered, report);
        Ok(match outcome {
            HumanAddOutcome::Sent(intent) => Placing::Resolved(HumanResolution {
                command_id: command_id.as_str().to_owned(),
                position_id: position.position_id.clone(),
                resolution: HumanResolutionKind::Issued,
                cause: intent,
                code: Some(HUMAN_ORDER_ISSUED.to_owned()),
            }),
            // At or under the stop: the line's own code (owner 10-15, audit #5 MED-2).
            HumanAddOutcome::Refused { code, detail }
                if code == super::human::BELOW_INVALIDATION =>
            {
                refused(HumanRefusal::new(super::human::BELOW_INVALIDATION, detail))
            }
            HumanAddOutcome::Refused { code, detail } => {
                refused(unplaceable(format!("{code}: {detail}")))
            }
            // A person's sell resting on the pair: the add waits (`HUMAN_SELL_RESTING`).
            HumanAddOutcome::Waits { code, detail } => Placing::Waits(HumanRefusal::new(
                super::human::HUMAN_ORDER_BLOCKED,
                format!("{code}: {detail}"),
            )),
        })
    }

    /// [`Rooms`] at this point of the tick: each link's outbox room less the
    /// frames the tick `gathered` for it so far — management's exits, adds and
    /// cancels, a person's orders and the planner's entries. A live account's
    /// frames travel the live link, every other frame the primary; without the
    /// live link every frame is the primary's (`DurableExecution::link_of`).
    ///
    /// A frame's account is read off what it is, as `commit_tick` routes it
    /// (8th audit I1-A): a plan's off its intent's account — a management
    /// exit's or add's id (`pm:<lot>:<cause>:<ns>`) does not end in the
    /// account's suffix (`plan::is_suffixed_lot`), so an id test missed every
    /// one of them and left the live room over-stated — and a cancel's off the
    /// lot that holds its order. A cancel whose lot is not found is counted on
    /// both links: room is never over-stated.
    fn rooms(&self, host: &HostService, gathered: &Gathered) -> Result<Rooms> {
        let live_accounts: BTreeSet<String> = if host.live_link_enabled() {
            self.accounts
                .iter()
                .filter(|account| account.mode.is_real_money())
                .map(|account| account.key.account_id().to_owned())
                .collect()
        } else {
            BTreeSet::new()
        };
        let plans_live = gathered
            .exits
            .iter()
            .chain(&gathered.entries)
            .filter(|plan| {
                plan.intents
                    .first()
                    .is_some_and(|intent| live_accounts.contains(intent.account().account_id()))
            })
            .count();
        // A cancel's account: the lot that holds its order (`Some(true)` = a live one).
        let cancel_live = |cancel: &CancelRequest| {
            self.lot_of_intent(&cancel.intent_id)
                .and_then(|position| self.manage.lot(&position))
                .map(|lot| live_accounts.contains(lot.account().account_id()))
        };
        let (mut cancels_live, mut cancels_unknown) = (0_usize, 0_usize);
        for cancel in &gathered.cancels {
            match cancel_live(cancel) {
                Some(true) => cancels_live += 1,
                Some(false) => {}
                None => cancels_unknown += 1,
            }
        }
        let frames = gathered.exits.len() + gathered.entries.len() + gathered.cancels.len();
        let left = |free: u64, used: usize| -> Result<usize> {
            let used =
                u64::try_from(used).map_err(|_| HostError::Contract("a tick's frames overflow"))?;
            usize::try_from(free.saturating_sub(used))
                .map_err(|_| HostError::Contract("the outbox room overflows"))
        };
        let primary = left(host.outbox_room()?, frames - plans_live - cancels_live)?;
        let live = match host.live_outbox_room()? {
            Some(free) => left(free, plans_live + cancels_live + cancels_unknown)?,
            None => 0,
        };
        Ok(Rooms {
            primary,
            live,
            live_accounts,
        })
    }

    /// Management's live frame budget at this point of the tick (§9-5, gate
    /// g4l; [`ManageRuntime::set_live_room`]): `Rooms::live` — the live
    /// link's room less every live frame the tick gathered so far, the same
    /// room a person's order and the planner's entries take — for the live
    /// accounts; `None` while no live link is open (every frame the primary's).
    fn live_room(&self, host: &HostService, gathered: &Gathered) -> Result<Option<LiveFrameRoom>> {
        if !host.live_link_enabled() {
            return Ok(None);
        }
        let rooms = self.rooms(host, gathered)?;
        Ok(Some(LiveFrameRoom {
            frames: u64::try_from(rooms.live)
                .map_err(|_| HostError::Contract("the outbox room overflows"))?,
            accounts: rooms.live_accounts,
        }))
    }

    /// States management's live frame budget ([`Runner::live_room`]) for the
    /// calls that follow. Each call takes what it sends from it and leaves the
    /// rest to the next, so it is stated again only where a frame management
    /// did not send was gathered since — at the tick's start, before each
    /// phase that calls management, and before each person's order (one may
    /// have placed an entry: `place_entry`). The planner's entries come after
    /// management's last call that can send one: opening a lot sends none
    /// (`ManageRuntime::open_entry`).
    fn state_live_room(&mut self, host: &HostService, gathered: &Gathered) -> Result<()> {
        let live = self.live_room(host, gathered)?;
        self.manage.set_live_room(live);
        Ok(())
    }

    /// One capital view and the open lots of every account: the one snapshot
    /// a tick plans, gates and expects its revision from, read at the instant
    /// the tick commits at.
    fn read_accounts(
        &self,
        host: &HostService,
        now: Time,
        reads_at: Time,
        spent: &mut AccountsSpent,
    ) -> Result<Vec<AccountRead>> {
        let started = std::time::Instant::now();
        let mut reads = Vec::with_capacity(self.accounts.len());
        let primary = primary_accounts(&self.accounts);
        for account in &self.accounts {
            let part = std::time::Instant::now();
            // OVERHAUL-1103 item 2: the broker reads at `reads_at` (`reads_instant`), the rest
            // at the tick's instant.
            let mut view = host.capital_view_at(&account.key, now, reads_at)?;
            spent.capital_view_ns += part.elapsed().as_nanos();
            // The ledger's own figures, before the broker's orderable cash lowers the free cash
            // (`paper_cash`) and the open plans reserve theirs: what the daily loss limit values.
            let ledger = view.clone();
            let (new_risk, order_capable, ledger_cash) = if account.is_shadow() {
                (Ok(()), true, None)
            } else {
                let cash = paper_cash(account, &mut view, host, reads_at.unix_ns);
                let ledger_cash = cash.as_ref().err().cloned();
                // Stale broker reads stop new risk only (FIX-1025 D2): the venue still takes
                // orders, so a protective sell's capability wait is not held on them.
                let capable = match &cash {
                    Ok(()) => true,
                    Err(why) => {
                        why.starts_with("PAPER_UNIVERSE_NOT_READY")
                            || why.starts_with(crate::execution::BROKER_READ_STALE)
                    }
                };
                // Audit #3 LOW-4: a live account takes new risk only while it is ON, read as
                // the live execd reads it — OFF plans nothing new (`LIVE_OFF`, named before
                // its cash: a person must turn it ON), so no intent check 5 refuses takes the
                // day's room (`live_new_risk_today`).
                let off = account
                    .mode
                    .is_real_money()
                    .then(|| host.live_off(account.key.account_id()))
                    .flatten();
                (off.map_or(cash, Err), capable, ledger_cash)
            };
            // The open lots' plans hold their cash before anything is judged (owner 2026-10-22).
            let funding = plan_reserve(&self.manage, &mut view)?;
            let mut new_risk = match new_risk {
                Ok(()) => self
                    .daily_loss_hold(host, account, &ledger, now)?
                    .map_or(Ok(()), Err),
                held => held,
            };
            // A live account's caps (lead 6e 10-14; 정민님 2026-10-25 a share of the broker
            // evaluation): the per-order cap, and what the day's cap leaves of its live BUYs
            // handed off today — the venue's measure and the venue's function
            // (`live_caps::cap_raw`), a share taken of the total the venue last sent while that
            // observation is valid. A cap that cannot be stated holds the account's new risk
            // with its code and both caps at 0 (no add or entry is sized past it): never none.
            let mut policy = account.policy.clone();
            if let Some((per_order_rule, daily_rule)) = account.live_caps {
                let cash = host.broker_cash(account.key.account_id());
                let basis = view.broker_equity.zip(cash).map(|(total, cash)| {
                    crate::execution::live_caps::CapBasis {
                        total_raw: i128::from(total.raw()),
                        as_of_ns: cash
                            .balance
                            .as_ref()
                            .map_or(cash.observed_at_ns, |balance| balance.as_of_ns),
                    }
                });
                let at = crate::execution::live_caps::CapAt {
                    money_scale: view.scale,
                    now_ns: now.unix_ns,
                    max_age_ns: basis.zip(cash).map_or(0, |(basis, cash)| {
                        cash.valid_until_ns.saturating_sub(basis.as_of_ns)
                    }),
                    market: account.key.market(),
                };
                let caps = crate::execution::live_caps::cap_raw(per_order_rule, basis, at, true)
                    .and_then(|per_order| {
                        crate::execution::live_caps::cap_raw(daily_rule, basis, at, false)
                            .map(|daily| (per_order, daily))
                    });
                let (per_order, daily_cap) = match caps {
                    Ok(caps) => caps,
                    Err(why) => {
                        if new_risk.is_ok() {
                            new_risk = Err(format!("{}: {}", why.code, why.detail));
                        }
                        (0, 0)
                    }
                };
                // F25 M3 follow-up: a live Toss account's daily share is one tally of every live
                // account of its credential (KR and US together inside the 100 %). The venue
                // states that tally with its cash (`daily_new_risk_sent`, what its admit judges);
                // this account's own sends since the venue's answer are in its own count — the
                // day takes whichever is more, so the planner never plans past the venue's room
                // (`VENUE_DAILY_NEW_RISK_CAP`). Another account's send after the venue's answer
                // is the venue's to refuse.
                let own_today =
                    host.live_new_risk_today(account.key.account_id(), view.scale, now)?;
                let shared_today = cash
                    .filter(|cash| cash.valid_until_ns >= now.unix_ns)
                    .and_then(|cash| cash.daily_new_risk_sent)
                    .filter(|sent| sent.scale() == view.scale)
                    .map(|sent| i128::from(sent.raw()));
                let today = shared_today.map_or(own_today, |shared| shared.max(own_today));
                let left = daily_cap.saturating_sub(today).max(0);
                let money = |raw: i128| {
                    Money::new(i64::try_from(raw).unwrap_or(i64::MAX), view.scale).map_err(|_| {
                        HostError::Contract("a live account's cap leaves no money value")
                    })
                };
                policy.live_caps = Some(LiveCaps {
                    per_order: money(per_order)?,
                    daily_left: money(left)?,
                });
            }
            let part = std::time::Instant::now();
            let lots = host.open_lots(&account.key)?;
            spent.open_lots_ns += part.elapsed().as_nanos();
            reads.push(AccountRead {
                key: account.key.clone(),
                policy,
                view,
                lots,
                mode: account.mode,
                new_risk,
                order_capable,
                venue: account.venue,
                primary: primary.contains(account.key.account_id()),
                funding,
                ledger_cash,
                reads_at_ns: reads_at.unix_ns,
            });
        }
        spent.reads += 1;
        spent.total_ns += started.elapsed().as_nanos();
        Ok(reads)
    }

    /// States the reads' plan reservations to management ([`ManageRuntime::set_plan_funding`]),
    /// and when they were read (`now`) and on what cash ([`Runner::plan_funding_stated`]).
    fn state_plan_funding(&mut self, reads: &[AccountRead], now: Time) {
        self.manage.set_plan_funding(
            reads
                .iter()
                .map(|read| (read.key.account_id().to_owned(), read.funding.clone()))
                .collect(),
        );
        self.funding_stated = reads
            .iter()
            .map(|read| {
                (
                    read.key.account_id().to_owned(),
                    FundingStated {
                        at_ns: now.unix_ns,
                        ledger_cash: read.ledger_cash.clone(),
                    },
                )
            })
            .collect();
    }

    /// `account_id`'s plan reservation as the last tick stated it ([`plan_reserve`]) — the cash
    /// it judged, what the funded lots' plans hold, what the unfunded ones would need, each lot —
    /// with when and on what cash; `None` before the runner first read the account. For a
    /// reader beside the runner (the paper status file); no decision reads it here.
    pub fn plan_funding_stated(&self, account_id: &str) -> Option<(&PlanFunding, &FundingStated)> {
        self.manage
            .plan_funding_of(account_id)
            .zip(self.funding_stated.get(account_id))
    }

    /// Whether `account` may open new risk in `instrument`: a Shadow account
    /// in its market's every instrument, a paper account in those of its
    /// tradable list only — none while the list is not known.
    fn tradable(&self, account_id: &str, instrument: &str) -> bool {
        match self.account(account_id).map(|account| &account.tradable) {
            Some(None) => true,
            Some(Some(Ok(list))) => list.contains(instrument),
            Some(Some(Err(_))) | None => false,
        }
    }

    /// The planner's facts of `instrument` at `now_ns` from its last view
    /// (`plan.rs` [`InstrumentFacts`]) — one constructor for the entries and
    /// the starters, `scale` the scenario's price scale.
    fn instrument_facts(
        &mut self,
        view: &TruthView,
        instrument: &str,
        scale: u8,
        family: Option<Family>,
        now_ns: i64,
    ) -> Result<InstrumentFacts> {
        let quote = self.quotes.quote(view.market, instrument, now_ns)?;
        let broker_band = self.quotes.broker_limits(view.market, instrument, now_ns);
        let mut facts = self.facts_with(view, instrument, scale, family, now_ns, quote);
        facts.broker_band = broker_band;
        Ok(facts)
    }

    /// [`Runner::instrument_facts`] with the book's answer given: the gate
    /// preview reads it through its own reader (`gate_preview.rs`).
    fn facts_with(
        &self,
        view: &TruthView,
        instrument: &str,
        scale: u8,
        family: Option<Family>,
        now_ns: i64,
        quote: Option<PreflightQuote>,
    ) -> InstrumentFacts {
        let mut facts = self.facts_at(view.market, instrument, scale, family, now_ns, quote);
        facts.session = view.session;
        facts.hidden_gem_grade = decided_grade(view);
        facts.zones = confluence_zones(view);
        facts.zones_as_of_ns = view
            .facts
            .get(&CapabilityId("STRUCTURE.CONFLUENCE".to_owned()))
            .map(|fact| fact.available_at_ns);
        facts
    }

    /// [`Runner::facts_with`] without a view: the session is the calendar's at `now_ns`, no
    /// `HIDDEN_GEM.GRADE`, no confluence bands (`zones` = `NO_VIEW`) — what the standing rank's
    /// hold sizes with (`runner/rank.rs`; none of the three moves a `RISK_BASED` size).
    fn facts_at(
        &self,
        market: MarketId,
        instrument: &str,
        scale: u8,
        family: Option<Family>,
        now_ns: i64,
        quote: Option<PreflightQuote>,
    ) -> InstrumentFacts {
        InstrumentFacts {
            market,
            session: self
                .composition
                .boot
                .calendar(market)
                .session_state(now_ns)
                .ok(),
            session_after_lead: self
                .composition
                .boot
                .calendar(market)
                .session_state(now_ns.saturating_add(super::plan::ENTRY_CLOSE_LEAD_NS))
                .ok(),
            // 2026-10-28 (정민님 17:2x): the planning pass's batch window — the US one 65 minutes
            // before its open (`resting::pre_open_batch`), KR's 15 minutes (08:45, OVERHAUL-1103 O-6).
            pre_open_orders: resting::pre_open_batch(
                self.composition.boot.calendar(market),
                now_ns,
            ),
            last_market_event_ns: self.market_events.get(instrument).copied(),
            quote,
            adv_turnover: self.adv_turnover(market, instrument, scale, now_ns),
            sector: self.sector_of(market, instrument, now_ns),
            family,
            hidden_gem_grade: None,
            sizing: self.sizing_context(market, instrument, scale, now_ns),
            macro_window: self.macro_dial(market, now_ns),
            price_band: self.price_band(market, instrument, now_ns),
            // Set by the caller that reads the book (`instrument_facts`).
            broker_band: None,
            zones: Err("NO_VIEW"),
            zones_as_of_ns: None,
        }
    }

    /// The feature layer's score inputs every supply of `market` reads (FEAT-SCORE-READINGS,
    /// feature-layer design §11 ①, de 2026-10-15), each with its own as-of: the boot calendar, the
    /// tick's ranking lists, the universe's members as sector heat reads them, the KR day-list
    /// receipts, and — only where the deployment has a basis table — the table's sector indexes
    /// with the lanes the basis book holds (an empty lane where it holds none; no index at all
    /// when it holds no lanes) and today's index rows. Once per account `Sources` on a tick that
    /// drafts anything; [`Runner::score_sources`] fills each instrument's part.
    fn score_market_sources(&self, sources: &mut Sources, market: MarketId, now_ns: i64) {
        use super::score_sources::{index_lane, list_receipts, rank_view, sector_index_book};
        sources.set_calendar(self.composition.boot.calendar_handle(market));
        let ranks = match market {
            MarketId::Kr => &self.rank_book,
            MarketId::Us => &self.us_rank_book,
        };
        sources.set_ranks(market, rank_view(ranks));
        let memo = self.sector_members_memo.lock().ok().and_then(|memo| {
            memo.as_ref()
                .filter(|(of, at, _)| *of == market && *at == now_ns)
                .map(|(_, _, members)| members.clone())
        });
        let members = memo.unwrap_or_else(|| {
            let members = self.sector_members(market, ranks, now_ns);
            if let Ok(mut memo) = self.sector_members_memo.lock() {
                *memo = Some((market, now_ns, members.clone()));
            }
            members
        });
        sources.set_sector_members(market, members);
        if market == MarketId::Kr {
            sources.set_kr_list_receipts(list_receipts(self.lake_inputs.kr_list_receipts(now_ns)));
        }
        if let Some(table) = self.regime_basis.table() {
            let lanes = self.regime_basis.sector_lanes(market, now_ns);
            let lane = |id: &str| {
                lanes
                    .as_deref()
                    .and_then(|lanes| lanes.get(id))
                    .map(index_lane)
                    .unwrap_or_default()
            };
            let indexes = if lanes.is_some() {
                table
                    .sector_indexes(market)
                    .into_iter()
                    .map(|id| (id.to_owned(), lane(id)))
                    .collect()
            } else {
                Vec::new()
            };
            let basis = table.market_basis(market);
            let book = match market {
                MarketId::Kr => &self.sector_index_book,
                MarketId::Us => &self.us_sector_index_book,
            };
            sources.set_sector_indexes(
                market,
                stock_features::SectorIndexes {
                    indexes,
                    basis: (basis.to_owned(), lane(basis)),
                    book: sector_index_book(book),
                },
            );
        }
    }

    /// The universe of `market` as sector heat reads it
    /// (`stock_features::score_inputs::SectorMember`): each member's atlas sector and cap as of
    /// `now_ns`, its change today — in the session the ranking line's, else its HOT M1 over its
    /// previous close; outside it the latest session's — its 20-session return (%) and whether a
    /// fresh list names it.
    fn sector_members(
        &self,
        market: MarketId,
        ranks: &super::ranks::RankBook,
        now_ns: i64,
    ) -> Vec<stock_features::score_inputs::SectorMember> {
        use stock_data::bar::to_f64;
        let bounds = stock_features::sector_context::today_bounds(
            self.composition.boot.calendar(market),
            market,
            now_ns,
        );
        let open_ns = bounds.map(|(open, _)| open);
        let in_session = bounds.is_some_and(|(open, close)| open <= now_ns && now_ns < close);
        let refs = self.grades.references();
        universe_of(
            &self.sources,
            &self.markets,
            self.derivation.as_ref(),
            market,
        )
        .into_iter()
        .map(|id| {
            let len = self.bars.completed_len(id, Timeframe::D1);
            let d1 = self.bars.bars(id, Timeframe::D1, len).unwrap_or(&[]);
            let listing = ranks.members.get(id);
            let today_pct = if in_session {
                let open = open_ns.unwrap_or(now_ns);
                let previous = d1
                    .iter()
                    .rev()
                    .find(|bar| bar.ts_ns() < open)
                    .map(|bar| to_f64(bar.close()));
                listing
                    .into_iter()
                    .flatten()
                    .find_map(|line| line.change_rate.as_deref()?.parse::<f64>().ok())
                    .or_else(|| {
                        let last = self.bars.latest_completed(id, Timeframe::M1)?;
                        let close = previous.filter(|close| *close > 0.0)?;
                        (last.bar.ts_ns() >= open)
                            .then(|| (to_f64(last.bar.close()) / close - 1.0) * 100.0)
                    })
            } else {
                match d1 {
                    [.., before, last] if to_f64(before.close()) > 0.0 => {
                        Some((to_f64(last.close()) / to_f64(before.close()) - 1.0) * 100.0)
                    }
                    _ => None,
                }
            };
            stock_features::score_inputs::SectorMember {
                instrument: id.to_owned(),
                sector: super::derive_grade::sector_of(refs, market, id, now_ns),
                cap: super::derive_grade::market_cap_of(refs, market, id, now_ns),
                today_pct: today_pct.filter(|change| change.is_finite()),
                return_pct: stock_features::score_inputs::sector_return(d1).map(|ret| ret * 100.0),
                listed: listing.is_some(),
            }
        })
        .collect()
    }

    /// The feature layer's score inputs of `instrument` (FEAT-SCORE-READINGS, feature-layer design
    /// §11 ①, de 2026-10-15) beside its `D1` lane and its gate inputs (`gate_sources`), each with
    /// its own as-of: its `M5` and `M1` lanes; the view's `REGIME.COMPOSITE`, `BREADTH.INTERNALS`,
    /// `STRUCTURE.TIERS`, `STRUCTURE.CONFLUENCE` and `SESSION.ACTIVITY` facts; its book and flow
    /// (`book_flow`, read by the caller's quote reader); its ask (`quote`'s); its KR flows; the
    /// time-of-day baseline at the instant its activity states ([`Runner::tod_baseline`]); its
    /// 3-month RS inputs ([`Runner::rs_inputs`]); and — where the market has sector indexes — its
    /// sector pick, `None` included (a pick not handed reads as no key).
    #[allow(clippy::too_many_arguments)]
    fn score_sources(
        &self,
        sources: &mut Sources,
        view: &TruthView,
        instrument: &str,
        scale: u8,
        quote: Option<PreflightQuote>,
        book_flow: stock_features::BookFlow,
        now_ns: i64,
    ) {
        use stock_features::score_inputs::{
            BREADTH_FACT, REGIME_FACT, SESSION_ACTIVITY_FACT, TIERS_FACT,
        };
        let market = view.market;
        for timeframe in [Timeframe::M5, Timeframe::M1] {
            sources.set_bars(
                market,
                instrument,
                timeframe,
                readable_bars(&self.bars, instrument, timeframe, scale, now_ns),
            );
        }
        super::score_sources::set_view_facts(
            sources,
            view,
            &[
                REGIME_FACT,
                BREADTH_FACT,
                TIERS_FACT,
                "STRUCTURE.CONFLUENCE",
                SESSION_ACTIVITY_FACT,
            ],
        );
        sources.set_book_flow(market, instrument, book_flow);
        if let Some(quote) = quote {
            sources.set_quote_ask(market, instrument, quote.ask());
        }
        if market == MarketId::Kr {
            sources.set_kr_flows(
                market,
                instrument,
                self.kr_flow.flows(instrument, &self.lake_inputs, now_ns),
            );
        }
        if let Some(baseline) = self.tod_baseline(view, instrument, now_ns) {
            sources.set_tod_baseline(market, instrument, baseline);
        }
        self.rs_sources(sources, market, instrument, now_ns);
        self.story_source(sources, market, instrument, now_ns);
    }

    /// What of `instrument`'s card the preview key must follow besides its scenario, bars, story
    /// and filings (`runner/rank.rs` `PreviewKey`): the as-of of the grade record the planner reads
    /// and the newest row of the session's AI reading — 0 for none.
    fn card_inputs_stamp(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> (i64, i64, i64) {
        let grade = self
            .lake_inputs
            .grade_record(market, instrument, now_ns)
            .map_or(0, |record| record.as_of_ns);
        // OVERHAUL-1103 O-18: the session the selection run the D3 filter reads judged (KR only).
        let select = if market == MarketId::Kr {
            match self.d3_select_reading(market, instrument, now_ns) {
                stock_strategy::candidate_tags::SelectReading::Judged { session, .. } => {
                    i64::from(chrono::Datelike::num_days_from_ce(&session))
                }
                stock_strategy::candidate_tags::SelectReading::Unknown(_) => 0,
            }
        } else {
            0
        };
        let ai = session_of(self.composition.boot.calendar(market), now_ns)
            .ok()
            .and_then(|session| {
                self.lake_inputs
                    .ai_reading(market, session.date, instrument, now_ns)
            })
            .map_or(0, |reading| {
                reading
                    .reviews
                    .values()
                    .map(|row| row.decided_at_ns)
                    .chain(reading.failures.values().map(|row| row.at_ns))
                    .max()
                    .unwrap_or(0)
            });
        (grade, ai, select)
    }

    /// OVERHAUL-1103 O-18: `instrument`'s selection-quality reading (`LakeInputs::select_quality`
    /// — `scrin_select`, its D3 filter, SB-16) of the latest completed session, else of the session
    /// before it: the KR morning chain judges the session before the morning it runs in, so the
    /// latest completed session has no run until the next morning (the junk filter's and the story
    /// run's same rule). An older run is never read — unknown, with why, and an unknown filter
    /// refuses nothing. The axis is KR only: another market is unknown at once.
    fn d3_select_reading(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> stock_strategy::candidate_tags::SelectReading {
        use stock_strategy::candidate_tags::SelectReading;
        if market != MarketId::Kr {
            return SelectReading::Unknown(format!(
                "{} 선정 품질 축 미생산(국장만)",
                market.code()
            ));
        }
        let calendar = self.composition.boot.calendar(market);
        let Some(session) = completed_session(calendar, now_ns) else {
            return SelectReading::Unknown(format!("{now_ns} 에 완료 세션 없음"));
        };
        let latest = self
            .lake_inputs
            .select_quality(market, instrument, now_ns, session);
        if matches!(latest, SelectReading::Judged { .. }) {
            return latest;
        }
        match super::liquidity_floor::previous_session(calendar, session).map(|before| {
            self.lake_inputs
                .select_quality(market, instrument, now_ns, before)
        }) {
            Some(judged @ SelectReading::Judged { .. }) => judged,
            _ => latest,
        }
    }

    /// OVERHAUL-1103 O-17: each open lot whose next announced earnings event reacts within
    /// `HELD_LOOKAHEAD_SESSIONS` of the decision's session ([`LotEarnings`]) — the lot note the
    /// tick line states once a lot and event; the desk's holdings axis shows the same file.
    fn lot_earnings(&self, now_ns: i64) -> Vec<LotEarnings> {
        use stock_strategy::playbook::earnings::{
            EarningsAhead, HELD_LOOKAHEAD_SESSIONS, LOT_EARNINGS_AHEAD, ahead,
        };
        let mut out = Vec::new();
        for lot in self
            .manage
            .lots()
            .filter(|lot| !lot.state().phase().is_terminal())
        {
            let market = lot.account().market();
            let instrument = lot.state().instrument_id().as_str();
            let calendar = self.composition.boot.calendar(market);
            let Ok(session) = session_of(calendar, now_ns) else {
                continue;
            };
            let trading = |day: NaiveDate| {
                stock_data::calendar::TradingDayVerdict::is_open_day(calendar, day)
                    .unwrap_or_else(|| day.weekday().num_days_from_monday() < 5)
            };
            if let EarningsAhead::InWindow {
                event, reaction, ..
            } = ahead(
                self.lake_inputs.earnings_file(market),
                instrument,
                session.date,
                local_date(market, now_ns),
                HELD_LOOKAHEAD_SESSIONS,
                &trading,
            ) {
                out.push(LotEarnings {
                    lot_id: lot.lot_id().as_str().to_owned(),
                    instrument: instrument.to_owned(),
                    note: format!(
                        "{LOT_EARNINGS_AHEAD}{{date={},hour={}}}",
                        event.date,
                        event.hour.code()
                    ),
                    date: event.date,
                    sessions: reaction.first,
                    source: event.source.code(),
                });
            }
        }
        out
    }

    /// OVERHAUL-1103 O-17: what the market's earnings events file states of `instrument` for a
    /// decision at `now_ns` — its session (`session_of`, the candidate rows' session), the
    /// calendar's open days, the deploy's window, whether the gate is on (both markets alike) and
    /// the rule's weak expectation under `rule_hold` (`runner.earnings`). `None` = the calendar
    /// names no session (nothing judged).
    pub(super) fn earnings_reading(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Option<stock_strategy::playbook::earnings::EarningsReading> {
        let calendar = self.composition.boot.calendar(market);
        let session = session_of(calendar, now_ns).ok()?;
        let policy = self.resting_policy.earnings;
        // A day the calendar cannot place (past its table) counts as a weekday's.
        let trading = |day: NaiveDate| {
            stock_data::calendar::TradingDayVerdict::is_open_day(calendar, day)
                .unwrap_or_else(|| day.weekday().num_days_from_monday() < 5)
        };
        let ahead = stock_strategy::playbook::earnings::ahead(
            self.lake_inputs.earnings_file(market),
            instrument,
            session.date,
            local_date(market, now_ns),
            policy.window_sessions,
            &trading,
        );
        // OVERHAUL-1103 O-17b: the rule's weak expectation defers only under `rule_hold`.
        let rule_weak = policy
            .rule_hold
            .then(|| {
                let file = self.lake_inputs.earnings_file(market)?;
                let row = file.instruments.get(instrument)?;
                let rule = stock_strategy::playbook::earnings::rule_expectation(row, market.code());
                (rule.weak == Some(true)).then(|| rule.reasons.join(" · "))
            })
            .flatten();
        Some(stock_strategy::playbook::earnings::EarningsReading {
            ahead,
            gated: policy.gates(market.code()),
            rule_weak,
        })
    }

    /// FLOW-1018 §1-3: `instrument`'s story inputs — its latest `scrin_story` run, or why there is
    /// none ([`super::runner_inputs::LakeInputs::story_run`]).
    fn story_source(&self, sources: &mut Sources, market: MarketId, instrument: &str, now_ns: i64) {
        // 2026-10-28: the grade fill's record of the name, which the planner prefers to the story
        // run's grade when it is no older (`StockGradeRecord::supersedes`).
        if let Some(record) = self.lake_inputs.grade_record(market, instrument, now_ns) {
            sources.set_grade_record(market, instrument, record);
        }
        // DESK-1101 I-4: the AI selection's reading of the name, from the file of the session the
        // instant belongs to — the candidate rows' session (`session_of`, never the bare local
        // date: after the close it is the next trading day's). None read: the rule decides.
        if let Ok(session) = session_of(self.composition.boot.calendar(market), now_ns)
            && let Some(reading) =
                self.lake_inputs
                    .ai_reading(market, session.date, instrument, now_ns)
        {
            sources.set_ai_reading(market, instrument, reading);
        }
        // OVERHAUL-1103 O-17: the name's next earnings events against the decision's session.
        if let Some(reading) = self.earnings_reading(market, instrument, now_ns) {
            sources.set_earnings(market, instrument, reading);
        }
        // OVERHAUL-1103 O-18: the selection run's reading of the name (its D3 filter), which a
        // package declaring `[entry] d3_filter_markets` refuses a new D3 entry on.
        if market == MarketId::Kr {
            sources.set_select_reading(
                market,
                instrument,
                self.d3_select_reading(market, instrument, now_ns),
            );
        }
        sources.set_story(
            market,
            instrument,
            self.lake_inputs
                .story_run(market, instrument, now_ns)
                .map_err(|(code, detail)| stock_features::score_inputs::Missing {
                    code,
                    value: 1,
                    detail,
                }),
        );
    }

    /// FLOW-1018 §1-3 (T1.3b): the preview facts of `views` — each instrument's with a ready
    /// candidate, as its latest view states them — kept for the display pass: four facts cloned, no
    /// card computed on the decision path.
    fn note_list_views(&mut self, views: &[TruthView]) {
        for view in views {
            let ready = self
                .scan
                .candidates()
                .open_for_instrument(&view.instrument)
                .iter()
                .any(|record| {
                    record.state() == stock_domain::candidate::CandidateState::ScenarioReady
                });
            if ready {
                let mut facts = Sources::default();
                super::score_sources::set_view_facts(
                    &mut facts,
                    view,
                    &super::candidate_lists::PREVIEW_FACTS,
                );
                self.list_view_facts
                    .insert(view.instrument.clone(), (view.market, facts));
            }
        }
    }

    /// OVERHAUL-1103 O-20: the preview facts of each instrument with a ready candidate that no view
    /// has shown since the boot — common truth's view of it at `now_ns`, the view the boot's views
    /// and the gate preview read ("Boot" step 6) — noted as a delivered view's are
    /// ([`Runner::note_list_views`]), for the previews alone: the scan's entry step is not handed
    /// it. A restart left them without until the instrument's next fact (11-03 22:25 KST, the US
    /// pre-open batch after the 16:37 boot: 9 seated US candidates `no_preview`, no order rested);
    /// an uninterrupted runner held their last view's. A view that does not read is kept with why
    /// (`list_view_unread`) and tried again at the next refresh; a later delivered view replaces
    /// what is noted here.
    fn fill_list_view_facts(&mut self, now_ns: i64) {
        let missing: BTreeSet<String> = self
            .scan
            .candidates()
            .iter()
            .filter(|record| {
                record.state() == stock_domain::candidate::CandidateState::ScenarioReady
                    && record.scenario().is_some()
            })
            .map(|record| record.id().instrument_id())
            .filter(|instrument| !self.list_view_facts.contains_key(*instrument))
            .map(str::to_owned)
            .collect();
        for instrument in missing {
            let Some(market) = self.markets.get(&instrument).copied() else {
                self.list_view_unread.insert(
                    instrument,
                    "the instrument is in no market of the deployment".to_owned(),
                );
                continue;
            };
            match self.composition.view(market, &instrument, 0, now_ns) {
                Ok(view) => {
                    self.list_view_unread.remove(&instrument);
                    self.note_list_views(std::slice::from_ref(&view));
                }
                Err(error) => {
                    self.list_view_unread.insert(instrument, error.to_string());
                }
            }
        }
    }

    /// Why the ready candidate `id` has no list preview or no rank basis (OVERHAUL-1103 O-20,
    /// the planning pass's `no_preview`): its preview's blank reason (the package version not
    /// active, the feature layer refusing the score supply), its instrument's view not read
    /// ([`super::candidate_lists::PREVIEW_VIEW_UNREADABLE`]), or no preview computed yet
    /// ([`super::candidate_lists::PREVIEW_NOT_COMPUTED`]).
    fn no_preview_code(&self, id: &stock_domain::candidate::CandidateId) -> String {
        use super::candidate_lists::{PREVIEW_NOT_COMPUTED, PREVIEW_VIEW_UNREADABLE};
        if let Some(preview) = self.list_previews.get(id.as_str()) {
            return match &preview.scores.c {
                Err(code) => code.clone(),
                Ok(_) => PREVIEW_NOT_COMPUTED.to_owned(),
            };
        }
        match self.list_view_unread.get(id.instrument_id()) {
            Some(why) => format!("{PREVIEW_VIEW_UNREADABLE}: {why}"),
            None => PREVIEW_NOT_COMPUTED.to_owned(),
        }
    }

    /// FLOW-1018 §1-3 (T1.3b): what a watched candidate's preview card reads of `instrument` in
    /// `market` at `now_ns` — its latest view's preview facts (`facts`), the daily lane, the KR
    /// flows, the RS and sector pick, the story, its disclosures (`polled`, with the acc_inputs
    /// list and the SEC receipts — the gate's very source, [`Runner::gate_sources`]) and the
    /// market's part — and no intraday lane, so the card's intraday and draft rows are unknown
    /// (`C_preview`: what is known without a trigger). Without the disclosures every preview's
    /// `no_news_window` was `NO_DISCLOSURE_SNAPSHOT` (10-26: 57 of 57 KR pullback previews) and
    /// `catalyst_today` read a receipt without its filings.
    fn preview_sources(
        &self,
        (market, facts): (MarketId, &Sources),
        instrument: &str,
        (scale, polled): (u8, Vec<PolledFiling>),
        now_ns: i64,
    ) -> Sources {
        let mut sources = facts.clone();
        sources.set_bars(
            market,
            instrument,
            Timeframe::D1,
            readable_bars(&self.bars, instrument, Timeframe::D1, scale, now_ns),
        );
        if market == MarketId::Kr {
            sources.set_kr_flows(
                market,
                instrument,
                self.kr_flow.flows(instrument, &self.lake_inputs, now_ns),
            );
        }
        self.rs_sources(&mut sources, market, instrument, now_ns);
        self.story_source(&mut sources, market, instrument, now_ns);
        sources.set_disclosures(
            market,
            instrument,
            disclosure::disclosure_source(
                self.derivation.as_ref().map(Derivation::acc_inputs),
                polled,
                &self.receipts_of(market, instrument, now_ns),
                market,
                instrument,
                now_ns,
            ),
        );
        self.score_market_sources(&mut sources, market, now_ns);
        sources
    }

    /// The grade floor (정민님 2026-10-20 "미장도 A,B,C 등급까지만 — 왜 D 등급까지 포함되어서
    /// 계산되는거지?"; 2026-10-25 "매매 등급도 A,B등급만", FIX-1025 C3): a ready candidate whose
    /// preview card (`plan::preview_card`, what is known without a trigger) grades outside the
    /// entry grades ([`RestingPolicy::entry_grades`], A and B by default) on a known score is
    /// parked — the scan does not evaluate its entry ([`super::scan::ScanRuntime::set_parked`]) —
    /// until a later preview (its scenario's revision, its last `D1` bar or its story session
    /// moved) grades it into them. The planner refuses such a card at the trigger anyway
    /// (`below_threshold`: `g19c4`, `g19c2`); the floor stops the per-tick work and the refusal
    /// rows before it. A D for lack of any known row (`score_ppm`
    /// none) is not parked: that is missing data, shown as such, not a grade. The previews are
    /// the display's cache, computed here only where their key moved (the display pass then finds
    /// them current), on this tick's views — a replay of the same inputs parks the same ones.
    fn park_below_grade_floor(&mut self, now_ns: i64, report: &mut TickReport) {
        self.refresh_list_previews(now_ns);
        let grades = &self.resting_policy.entry_grades;
        let parked: BTreeSet<String> = self
            .list_previews
            .iter()
            .filter(|(_, preview)| {
                let grade = preview.scores.grade.as_deref();
                preview.scores.c.is_ok() && grade.is_some_and(|grade| !grades.admits_code(grade))
            })
            .map(|(id, _)| id.clone())
            .collect();
        report.grade_parked = parked.len();
        self.scan.set_parked(parked);
    }

    /// One alert instant of `candidate` (`alert_event`, FIX-1025 E10): `None` when the runner places
    /// the candidate's instrument in no market (it trades nowhere — the scan's refusal says so).
    fn alert_event(
        &self,
        kind: &str,
        candidate: &CandidateId,
        at_ns: i64,
        code: String,
        detail: serde_json::Value,
    ) -> Option<stock_domain::sqlite::day_records::AlertEvent> {
        let market = *self.markets.get(candidate.instrument_id())?;
        Some(stock_domain::sqlite::day_records::AlertEvent {
            market: market.code().to_owned(),
            kind: kind.to_owned(),
            subject: candidate.as_str().to_owned(),
            symbol: Some(candidate.instrument_id().to_owned()),
            session: local_date(market, at_ns).format("%Y-%m-%d").to_string(),
            at_ns,
            code,
            detail_json: detail.to_string(),
        })
    }

    /// FIX-1025 E9: the §2 gates' verdicts of `report`'s tick on the names that became no
    /// candidate — a discovery excluded, a lane skipped for its `STRUCTURE.SETUPS` fact — into the
    /// day's records (`candidate_day_gate`), each once per code.
    fn note_gate_names(&mut self, report: &TickReport) {
        use stock_domain::sqlite::day_records::GateName;
        let at_ns = report.now.unix_ns;
        for excluded in &report.universe_excluded {
            let Some(market) = self.markets.get(&excluded.instrument).copied() else {
                continue;
            };
            self.day_book.note_gate_name(GateName {
                session: excluded.session.format("%Y-%m-%d").to_string(),
                market: market.code().to_owned(),
                symbol: excluded.instrument.clone(),
                kind: "UNIVERSE_EXCLUDED".to_owned(),
                code: excluded.code.to_owned(),
                detail: Some(excluded.detail.clone()),
                strategy: Some(excluded.strategy.clone()),
                at_ns,
            });
        }
        for skipped in &report.setups_not_healthy {
            self.day_book.note_gate_name(GateName {
                session: skipped.session.format("%Y-%m-%d").to_string(),
                market: skipped.market.code().to_owned(),
                symbol: skipped.instrument.clone(),
                kind: "SETUPS_NOT_HEALTHY".to_owned(),
                code: skipped.quality.code().to_owned(),
                detail: Some(skipped.detail.clone()),
                strategy: None,
                at_ns,
            });
        }
    }

    /// FIX-1025 E10: each market's junk census that moved, its session's one alert row (the
    /// counts the desk's data health and alert centre show).
    fn note_junk_census(&mut self, moved: &[super::junk_filter::JunkHealth], at_ns: i64) {
        for health in moved {
            let session = health.session.format("%Y-%m-%d").to_string();
            let causes: serde_json::Map<String, serde_json::Value> = health
                .causes
                .iter()
                .map(|(cause, n)| ((*cause).to_owned(), serde_json::Value::from(*n)))
                .collect();
            self.day_book
                .note_census(stock_domain::sqlite::day_records::AlertEvent {
                    market: health.market.code().to_owned(),
                    kind: stock_domain::sqlite::day_records::ALERT_CENSUS_KIND.to_owned(),
                    subject: format!("{}:{session}", health.market.code()),
                    symbol: None,
                    session,
                    at_ns,
                    code: health.state.to_owned(),
                    detail_json: serde_json::json!({
                        "judged": health.judged,
                        "junk": health.junk,
                        "pass": health.pass,
                        "pass_partial": health.pass_partial,
                        "unjudged": health.unjudged,
                        "unjudged_ppm": health.unjudged_ppm,
                        "causes": causes,
                    })
                    .to_string(),
                });
        }
    }

    /// FIX-1025 E9: the gate preview's verdicts into their candidates' day rows — the verdict's
    /// codes, its words and numbers with the candidate and the account, at its instant — each
    /// stated when its codes move ([`super::day_book::DayBook::note_gate`]). A verdict whose slot
    /// has nothing to state builds no detail (`DayBook::gate_settled`; OVERHAUL-1103 item 3).
    fn note_gate_previews(&mut self, previews: &[GatePreview]) {
        use stock_domain::sqlite::day_records::{CandidateGate, GateVerdict};
        for preview in previews {
            let Ok(session) = session_of(
                self.composition.boot.calendar(preview.market),
                preview.at_ns,
            ) else {
                continue;
            };
            let id = &preview.candidate_id;
            let slot = (
                session.date.format("%Y-%m-%d").to_string(),
                preview.market.code().to_owned(),
                id.instrument_id().to_owned(),
                format!("{}@{}", id.strategy_id(), id.strategy_version()),
            );
            let codes = preview.code();
            if self.day_book.gate_settled(&slot, &codes) {
                continue;
            }
            let (session, market, symbol, strategy) = slot;
            let mut detail = preview.detail();
            if let Some(map) = detail.as_object_mut() {
                map.insert("candidate_id".to_owned(), id.as_str().into());
                map.insert("account".to_owned(), preview.account_id.clone().into());
            }
            let verdict = match &preview.outcome {
                PreviewOutcome::Passes(_) => "PASS",
                PreviewOutcome::Refused { .. } => "REFUSED",
                PreviewOutcome::NotPreviewed { .. } => "NOT_PREVIEWED",
            };
            self.day_book.note_gate(CandidateGate {
                session,
                market,
                symbol,
                strategy,
                gate: GateVerdict {
                    verdict: verdict.to_owned(),
                    codes,
                    detail_json: detail.to_string(),
                    at_ns: preview.at_ns,
                },
            });
        }
    }

    /// FIX-1025 B6: the cards the planner judged a tick's drafts on (`PlanBatch::cards`,
    /// `StarterBatch::cards`) into the day's records — a candidate whose scenario formed and
    /// triggered in one tick was never a ready candidate a list preview graded
    /// ([`Runner::refresh_list_previews`]), and it is the one that trades. Each is noted on its
    /// candidate's record as the scan holds it now, on `market`'s session at `now_ns`, with the
    /// stock grade the gate judged it on (DESK-1101 P1-1); a record the scan no longer holds, or an
    /// instant no session holds, notes nothing. Each card, whatever its grade, also goes on the
    /// `card_day` tape with its rows' causes (정민님 2026-11-03, `card_tape.rs`) — the record or not.
    fn note_planned_cards<'c>(
        &mut self,
        market: MarketId,
        cards: impl Iterator<
            Item = &'c (
                CandidateId,
                stock_strategy::playbook::score::ScoreCard,
                super::plan::EntryStockGrade,
                super::plan::CardCauses,
            ),
        >,
        now_ns: i64,
    ) {
        let Ok(session) = session_of(self.composition.boot.calendar(market), now_ns) else {
            return;
        };
        let date = session.date;
        let session = date.format("%Y-%m-%d").to_string();
        for (candidate, card, grade, causes) in cards {
            self.card_tape.note(super::card_tape::CardSight::of(
                super::card_tape::Source::Planned,
                (market, date),
                candidate,
                (card, grade, causes),
                now_ns,
            ));
            let Some(record) = self.scan.candidates().get(candidate) else {
                continue;
            };
            if let Some(note) = super::day_book::note_of(&session, market, record, card, grade) {
                self.day_book.note(note);
            }
        }
    }

    /// FLOW-1018 §1-3 (T1.3b): the preview scores of the scan's ready candidates, each on its
    /// instrument's latest view's facts ([`Runner::note_list_views`]; one no view of has come for
    /// yet waits for one) and computed again only when its scenario's revision, its last completed
    /// `D1` bar or its story run's session moved. A closed candidate's leave, and so do the facts
    /// of an instrument with no candidate open.
    fn refresh_list_previews(&mut self, now_ns: i64) {
        use super::candidate_lists::{ListPreview, ListScores};
        self.fill_list_view_facts(now_ns);
        let mut fresh = Vec::new();
        for record in self.scan.candidates().iter() {
            if record.state() != stock_domain::candidate::CandidateState::ScenarioReady {
                continue;
            }
            let Some(scenario) = record.scenario() else {
                continue;
            };
            let instrument = record.id().instrument_id();
            let Some((market, facts)) = self.list_view_facts.get(instrument) else {
                continue;
            };
            let scale = scenario.coordinates().entry().scale();
            let d1_end = last_readable_end(&self.bars, instrument, Timeframe::D1, scale, now_ns)
                .unwrap_or(0);
            let story = self.lake_inputs.story_session(*market, instrument, now_ns);
            let polled = self.polled_of(*market, instrument, now_ns);
            let key = (
                scenario.revision(),
                d1_end,
                story,
                polled.len(),
                self.card_inputs_stamp(*market, instrument, now_ns),
            );
            if self
                .list_previews
                .get(record.id().as_str())
                .is_some_and(|held| held.key == key)
                && self
                    .rank_basis
                    .get(record.id().as_str())
                    .is_some_and(|held| held.key == key)
            {
                continue;
            }
            let member = self
                .active
                .members
                .get(record.id().strategy_id())
                .filter(|member| {
                    member.verified.compiled.frozen.ir.identity.version
                        == record.id().strategy_version()
                });
            let mut basis = None;
            let mut day = None;
            let mut sight = None;
            let scores = match member {
                None => ListScores::blank(super::candidate_lists::PACKAGE_VERSION_NOT_ACTIVE),
                Some(member) => {
                    let sources =
                        self.preview_sources((*market, facts), instrument, (scale, polled), now_ns);
                    match super::plan::preview_card(
                        record,
                        &member.verified.compiled.frozen.ir,
                        *market,
                        &sources,
                        now_ns,
                    ) {
                        Ok(card) => {
                            let scores = ListScores::of(card.score());
                            // The day's records (FIX-1025 B6, `day_book.rs`): the same card, and
                            // the stock grade the gate would judge it on (DESK-1101 P1-1).
                            if let Some((score, grade)) = card.day_card()
                                && let Ok(session) =
                                    session_of(self.composition.boot.calendar(*market), now_ns)
                            {
                                // Every grade, A to D, before the day records keep A/B only
                                // (정민님 2026-11-03, `card_tape.rs`).
                                sight = card.causes().map(|causes| {
                                    super::card_tape::CardSight::of(
                                        super::card_tape::Source::Preview,
                                        (*market, session.date),
                                        record.id(),
                                        (score, &grade, &causes),
                                        now_ns,
                                    )
                                });
                                day = super::day_book::note_of(
                                    &session.date.format("%Y-%m-%d").to_string(),
                                    *market,
                                    record,
                                    score,
                                    &grade,
                                );
                            }
                            // The standing rank's inputs, on the same key (정민님 2026-10-21).
                            basis = Some(self.rank_basis_of(
                                (*market, instrument, scale),
                                card,
                                &sources,
                                key,
                                now_ns,
                            ));
                            scores
                        }
                        Err(_) => ListScores::blank(super::candidate_lists::PREVIEW_SUPPLY_REFUSED),
                    }
                }
            };
            fresh.push((
                record.id().as_str().to_owned(),
                ListPreview { key, scores },
                basis,
                day,
                sight,
            ));
        }
        for (id, preview, basis, day, sight) in fresh {
            if let Some(sight) = sight {
                self.card_tape.note(sight);
            }
            if let Some(day) = day {
                self.day_book.note(day);
            }
            match basis {
                Some(basis) => {
                    self.rank_basis.insert(id.clone(), basis);
                }
                None => {
                    self.rank_basis.remove(&id);
                }
            }
            self.list_previews.insert(id, preview);
        }
        let (open, instruments): (BTreeSet<String>, BTreeSet<String>) = self
            .scan
            .candidates()
            .iter()
            .filter(|record| record.is_open())
            .map(|record| {
                (
                    record.id().as_str().to_owned(),
                    record.id().instrument_id().to_owned(),
                )
            })
            .unzip();
        self.list_previews.retain(|id, _| open.contains(id));
        self.rank_basis.retain(|id, _| open.contains(id));
        self.list_view_facts
            .retain(|instrument, _| instruments.contains(instrument));
        self.list_view_unread
            .retain(|instrument, _| instruments.contains(instrument));
    }

    /// FLOW-1018 §1-3 (T1.3b): the watch and candidate lists at `now_ns` — every candidate of the
    /// scan's registry placed by [`super::candidate_lists::place`] on its market's session today,
    /// each listed one with its preview scores, refreshed first where they moved
    /// (`Runner::refresh_list_previews`) — for the display pass to publish. Nothing here
    /// decides, and no decision reads it.
    pub fn candidate_lists(&mut self, now_ns: i64) -> super::candidate_lists::ListsPass {
        use super::candidate_lists::{
            ListScores, ListsPass, Member, Off, PREVIEW_NOT_COMPUTED, entry_code, place,
        };
        self.refresh_list_previews(now_ns);
        let mut pass = ListsPass::default();
        // One first-filter verdict per instrument and pass: an instrument's candidates share it
        // (2026-10-20 the pass judged it once per candidate, ~3,600 a minute, up to 36 s).
        let mut screened: BTreeMap<
            (&'static str, String),
            std::result::Result<super::candidate_lists::FirstFilter, String>,
        > = BTreeMap::new();
        for record in self.scan.candidates().iter() {
            let instrument = record.id().instrument_id();
            let Some(market) = self.display_market(instrument) else {
                continue;
            };
            let session = stock_features::sector_context::today_bounds(
                self.composition.boot.calendar(market),
                market,
                now_ns,
            );
            let id = record.id().as_str().to_owned();
            // FLOW-1018 §1-1 / §1-3 (T1.1): the instrument's first-filter screen now — a holding
            // junk rule takes the row off both lists (display only: the candidate keeps its life).
            let mut screen = || {
                screened
                    .entry((market.code(), instrument.to_owned()))
                    .or_insert_with(|| {
                        let calendar = self.composition.boot.calendar(market);
                        completed_session(calendar, now_ns).map_or_else(
                            || Ok(super::candidate_lists::first_filter_unplaced()),
                            |completed| {
                                super::candidate_lists::first_filter(&junk_filter::judge_at(
                                    &self.lake_inputs,
                                    market,
                                    instrument,
                                    (completed, calendar),
                                    now_ns,
                                ))
                            },
                        )
                    })
                    .clone()
            };
            match (
                place(record, session, now_ns),
                record.scenario(),
                record.entry(),
            ) {
                (Ok((list, why)), Some(scenario), Some(entry)) => match screen() {
                    Ok(first_filter) => pass.members.push(Member {
                        scores: self.list_previews.get(&id).map_or_else(
                            || ListScores::blank(PREVIEW_NOT_COMPUTED),
                            |held| held.scores.clone(),
                        ),
                        candidate_id: id,
                        instrument_id: instrument.to_owned(),
                        market: market.code().to_owned(),
                        strategy_id: record.id().strategy_id().to_owned(),
                        list,
                        why,
                        entry_state: entry_code(entry),
                        scenario: (scenario.scenario_id().to_owned(), scenario.revision()),
                        first_filter,
                    }),
                    Err(reason) => {
                        pass.off.insert(
                            id,
                            Off {
                                instrument_id: instrument.to_owned(),
                                market: market.code().to_owned(),
                                reason,
                            },
                        );
                    }
                },
                (Ok(_), _, _) => {
                    pass.off.insert(
                        id,
                        Off {
                            instrument_id: instrument.to_owned(),
                            market: market.code().to_owned(),
                            reason: super::candidate_lists::NO_SCENARIO.to_owned(),
                        },
                    );
                }
                (Err(reason), _, _) => {
                    pass.off.insert(
                        id,
                        Off {
                            instrument_id: instrument.to_owned(),
                            market: market.code().to_owned(),
                            reason,
                        },
                    );
                }
            }
        }
        pass
    }

    /// `instrument`'s sector RS sources: its 3-month RS inputs ([`Runner::rs_inputs`]) and —
    /// where the market has sector indexes — its sector pick, `None` included (a pick not handed
    /// reads as no key). An entry's score reads them ([`Runner::score_sources`]), and so does the
    /// planner's sector role for a held lot (FLOW-1018 §1-4).
    fn rs_sources(&self, sources: &mut Sources, market: MarketId, instrument: &str, now_ns: i64) {
        sources.set_rs(
            market,
            instrument,
            self.rs_inputs(market, instrument, now_ns),
        );
        if let Some(table) = self.regime_basis.table() {
            let refs = self.grades.references();
            let key = match market {
                MarketId::Kr => {
                    super::derive_grade::sector_code_of(refs, market, instrument, now_ns)
                }
                MarketId::Us => super::derive_grade::sector_of(refs, market, instrument, now_ns),
            };
            sources.set_sector_pick(
                market,
                instrument,
                key.map(|key| {
                    super::score_sources::sector_pick(table.sector_index_of(market, &key))
                }),
            );
        }
    }

    /// The time-of-day baseline `instrument`'s `rvol_tod` reads at `now_ns`
    /// (`stock_features::TodBaseline`; the layer's `score_inputs::rvol_tod`): asked at the
    /// session, cutoff (its regular open) and offset the view's healthy `SESSION.ACTIVITY` of
    /// today states, on the session's share count — the ledger knowable at the cutoff; one that
    /// cannot be read is the answer `RVOL_TOD_SHARE_ACTIONS_UNREADABLE`. `None` where the reading
    /// stops before its baseline (no healthy activity of today with its volume and start, no
    /// cutoff).
    fn tod_baseline(
        &self,
        view: &TruthView,
        instrument: &str,
        now_ns: i64,
    ) -> Option<stock_features::TodBaseline> {
        use super::derive::{SESSION_ACTIVITY, SESSION_START_NS, SESSION_VOLUME};
        let id = CapabilityId(SESSION_ACTIVITY.to_owned());
        if view.capabilities.get(&id).map(|state| state.quality) != Some(Quality::Healthy) {
            return None;
        }
        let fact = view.facts.get(&id)?;
        fact.values.get(SESSION_VOLUME)?;
        let start = fact.values.get(SESSION_START_NS)?.raw();
        let market = view.market;
        let tz = market_tz(market);
        let date = local_datetime(start, tz).date_naive();
        if date != local_datetime(now_ns, tz).date_naive() {
            return None;
        }
        let calendar = self.composition.boot.calendar(market);
        let cutoff = liquidity_floor::session_cutoff(calendar, date)?;
        let elapsed = now_ns.saturating_sub(start);
        let past = match self.price_basis().share_actions(market, instrument, cutoff) {
            Some(Err(why)) => Err((
                "RVOL_TOD_SHARE_ACTIONS_UNREADABLE",
                1,
                format!("the share actions of {instrument} cannot be read: {why}"),
            )),
            actions => {
                let actions = actions.and_then(std::result::Result::ok);
                self.regular.tod_baseline_on(
                    market,
                    calendar,
                    instrument,
                    date,
                    cutoff,
                    elapsed,
                    actions.as_ref(),
                )
            }
        };
        Some(stock_features::TodBaseline {
            session: date,
            cutoff_ns: cutoff,
            elapsed_ns: elapsed,
            past,
        })
    }

    /// FLOW-1018 §1-7 '프로필' (G2 strategy audit M4): the past sessions' cumulative profiles of a
    /// held `instrument` for the session of `now_ns` as the derivation holds them
    /// ([`Derivation::tod_profiles`], set with the session's inputs from `regular_sessions.rs`
    /// `tod_profiles_on` — one source with the intraday setups), with the session's regular open;
    /// `TOD_PROFILES_NOT_SET` when the derivation holds none for it. `None` on a day the calendar
    /// has no session. Public for the end-to-end test that pins the key namespace (lead 10-18: the
    /// held lot's instrument id is the views' — `tests/runner.rs`
    /// `a_held_lot_reads_the_time_of_day_profiles_its_views_set`).
    pub fn held_tod_profiles(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Option<stock_features::TodProfiles> {
        let session = local_datetime(now_ns, market_tz(market)).date_naive();
        let open_ns =
            liquidity_floor::session_cutoff(self.composition.boot.calendar(market), session)?;
        // G2 safety audit 2 LOW ④: profiles read as stored when no share-action ledger was read
        // (the derivation's `share_rebase(None)` = 1) are on a basis not known — said so, never
        // compared (`manage/profile.rs` `tod_basis_unknown`).
        let basis = match self
            .price_basis()
            .share_actions(market, instrument, open_ns)
        {
            None => Err(
                "RVOL_TOD_SHARE_BASIS_UNKNOWN:no share-action ledger read for the market"
                    .to_owned(),
            ),
            Some(Err(why)) => Err(format!("RVOL_TOD_SHARE_ACTIONS_UNREADABLE:{why}")),
            Some(Ok(_)) => Ok(()),
        };
        let profiles = match (
            basis,
            self.derivation
                .as_ref()
                .and_then(|derivation| derivation.tod_profiles(instrument, session)),
        ) {
            (Err(why), _) => Err(why),
            (Ok(()), Some(Ok(profiles))) => {
                Ok(profiles.iter().map(|profile| profile.to_vec()).collect())
            }
            (Ok(()), Some(Err(why))) => Err(why.clone()),
            (Ok(()), None) => Err("TOD_PROFILES_NOT_SET".to_owned()),
        };
        Some(stock_features::TodProfiles {
            session,
            open_ns,
            profiles,
        })
    }

    /// `instrument`'s 3-month RS inputs at `now_ns` (`stock_features::RsInputs`; the layer's
    /// `score_inputs::rs_readings`): its continuous adjusted `D1` as of the instant, the index its
    /// market RS reads ([`Runner::rs_index`]) with that index's `D1`, and its atlas sector's peers
    /// over its own RS window — each peer with a cap, its return on its adjusted series (cached per
    /// window and basis generation) — or why there are none.
    /// `market`'s universe by sector at `now_ns`: each member with a sector and a market cap, in
    /// universe order (the order the peers were read in before C2), computed once per market and
    /// instant ([`Runner::sector_peers_memo`]).
    fn sector_peer_map(&self, market: MarketId, now_ns: i64) -> SectorPeerMap {
        if let Ok(memo) = self.sector_peers_memo.lock()
            && let Some((at, map)) = memo.get(market.code())
            && *at == now_ns
        {
            return map.clone();
        }
        let refs = self.grades.references();
        let mut map: BTreeMap<String, Vec<(String, f64)>> = BTreeMap::new();
        for peer in universe_of(
            &self.sources,
            &self.markets,
            self.derivation.as_ref(),
            market,
        ) {
            let Some(sector) = super::derive_grade::sector_of(refs, market, peer, now_ns) else {
                continue;
            };
            let Some(cap) = super::derive_grade::market_cap_of(refs, market, peer, now_ns) else {
                continue;
            };
            map.entry(sector).or_default().push((peer.to_owned(), cap));
        }
        let map = std::sync::Arc::new(map);
        if let Ok(mut memo) = self.sector_peers_memo.lock() {
            memo.insert(market.code(), (now_ns, map.clone()));
        }
        map
    }

    fn rs_inputs(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> stock_features::RsInputs {
        use stock_features::score_geometry::{rs_window, window_return_pct};
        use stock_features::score_inputs::Missing;
        let calendar = self.composition.boot.calendar(market);
        let lane = |id: &str| -> Vec<stock_data::bar::Bar> {
            let len = self.bars.completed_len(id, Timeframe::D1);
            self.bars
                .bars(id, Timeframe::D1, len)
                .map(<[_]>::to_vec)
                .unwrap_or_default()
        };
        let basis = self.price_basis();
        let own_lane = lane(instrument);
        let own_series = basis.series(market, instrument, &own_lane, Some(calendar), now_ns);
        let own = own_series.last_segment();
        let index = self.rs_index(market, instrument, now_ns).map(|index| {
            let bars = lane(&index);
            (index, bars)
        });
        let sector_peers = (|| {
            let (start, end) = rs_window(own, |_| true)?.ok_or_else(|| Missing {
                code: "D1_HISTORY_SHORT",
                value: 0,
                detail: "no window end".to_owned(),
            })?;
            let refs = self.grades.references();
            let sector = super::derive_grade::sector_of(refs, market, instrument, now_ns)
                .ok_or_else(|| Missing {
                    code: "SECTOR_UNMAPPED",
                    value: 1,
                    detail: format!("{instrument}: no atlas sector as of the decision"),
                })?;
            let generation = basis.generation();
            let mut peers = Vec::new();
            let by_sector = self.sector_peer_map(market, now_ns);
            for (peer, cap) in by_sector.get(sector.as_str()).into_iter().flatten() {
                let (peer, cap) = (peer.as_str(), *cap);
                if peer == instrument {
                    continue;
                }
                let key = (peer.to_owned(), start, end, generation);
                let cached = self
                    .rs_member_returns
                    .lock()
                    .ok()
                    .and_then(|cache| cache.get(&key).copied());
                let ret = match cached {
                    Some(ret) => ret,
                    None => {
                        let peer_lane = lane(peer);
                        let series = basis.series(market, peer, &peer_lane, Some(calendar), now_ns);
                        let ret = window_return_pct(series.last_segment(), start, end);
                        if let Ok(mut cache) = self.rs_member_returns.lock() {
                            // One trading day's windows at a time, bounded.
                            if cache.len() > 50_000 {
                                cache.clear();
                            }
                            cache.insert(key, ret);
                        }
                        ret
                    }
                };
                if let Some(ret) = ret {
                    peers.push((cap, ret));
                }
            }
            Ok(stock_features::SectorPeers {
                window: (start, end),
                peers,
            })
        })();
        stock_features::RsInputs {
            own_adjusted_d1: own.to_vec(),
            index,
            sector_peers,
        }
    }

    /// The disclosure seeds at `now_ns` (정민님 2026-11-03, `discovery.rs`
    /// [`super::discovery::CatalystSeed`]): KR filings first seen since the previous
    /// session's close whose title is a catalyst, while today's session has not completed.
    /// Each seed is logged once (`CATALYST_SEED`) — the line a disclosure candidate is
    /// measured from. US has no market-wide pre-market filing feed: none.
    fn catalyst_seeds(&mut self, now_ns: i64) -> Vec<super::discovery::CatalystSeed> {
        let Some(since) = self
            .bars
            .calendar(MarketId::Kr)
            .and_then(|calendar| super::discovery::seed_since(calendar, MarketId::Kr, now_ns))
        else {
            return Vec::new();
        };
        let filings = self.lake_inputs.kr_filings_since(since, now_ns);
        let seeds = super::discovery::catalyst_seeds(&filings);
        for seed in &seeds {
            if self.seeds_logged.insert(seed.filing.clone()) {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "CATALYST_SEED",
                        "market": seed.market.code(),
                        "instrument": seed.instrument,
                        "filing": seed.filing,
                        "title": seed.title,
                        "available_at_ns": seed.available_at_ns,
                        "at_ns": now_ns,
                    })
                );
            }
        }
        seeds
    }

    /// SB-65 (a): the REST minutes of today's session (the market-local date
    /// of `now_ns`) of every observing intraday momentum candidate, KR and US —
    /// the collector's REST tape (`bars_rest`, `stock_stream::tape`, the
    /// default bucket layout), rows knowable at `now_ns`, the highest revision
    /// of each minute — which the rule stitches in front of a socket lane that
    /// did not start at the open, or reads alone where the socket holds no lane
    /// (`discovery.rs` `momentum_session`, `compose_momentum`). KR since 11-03:
    /// on 11-02 all 257 KR candidates ended unfired — 109 with no lane, 148
    /// with a lane from a mid-session slot — while the tape held 406 names from
    /// 09:00. A name with none read (no lake root, no partition, a read that
    /// failed) has no entry: its lane stands as it is. Each bucket partition is
    /// read once a call, whatever number of names it holds.
    fn rest_minutes(&self, now_ns: i64) -> super::discovery::RestMinutes {
        let mut rest = super::discovery::RestMinutes::new();
        let Some(root) = self.lake_root.as_deref() else {
            return rest;
        };
        let mut wanted: BTreeMap<String, std::collections::BTreeSet<&str>> = BTreeMap::new();
        for record in self.scan.candidates().iter() {
            let id = record.id();
            let instrument = id.instrument_id();
            if record.state() != CandidateState::Observing
                || id.structural_scope()
                    != stock_strategy::registry::policy::M1_INTRADAY_MOMENTUM_SCOPE
            {
                continue;
            }
            let market = if stock_stream::hot::is_krx_short_code(instrument) {
                MarketId::Kr
            } else {
                MarketId::Us
            };
            let date = local_datetime(now_ns, market_tz(market))
                .date_naive()
                .to_string();
            let Ok(domain) = stock_domain::lake::bars_partition_bucketed(
                market,
                Timeframe::M1,
                &date,
                instrument,
                stock_domain::lake::INTRADAY_DEFAULT_BUCKETS,
            ) else {
                continue;
            };
            let Ok(partition) = stock_lake::layout::from_domain_partition(
                stock_stream::pipeline::BARS_DATASET,
                &domain,
            ) else {
                continue;
            };
            wanted.entry(partition).or_default().insert(instrument);
        }
        for (partition, names) in &wanted {
            let Ok(Some(committed)) = stock_stream::pipeline::read_committed_bars_in(
                root,
                stock_stream::tape::TAPE_DATASET,
                partition,
                u64::MAX,
            ) else {
                continue;
            };
            let mut minutes: BTreeMap<&str, BTreeMap<i64, (u32, stock_data::bar::Bar)>> =
                BTreeMap::new();
            for row in committed
                .rows
                .iter()
                .filter(|row| row.pit_available_at_ns <= now_ns)
            {
                let Some(name) = names.get(row.instrument_id.as_str()) else {
                    continue;
                };
                let price = |raw: i64| Price::new(raw, row.price_scale).ok();
                let (Some(open), Some(high), Some(low), Some(close)) = (
                    price(row.open),
                    price(row.high),
                    price(row.low),
                    price(row.close),
                ) else {
                    continue;
                };
                let Ok(bar) =
                    stock_data::bar::Bar::new(row.ts_ns, open, high, low, close, row.volume)
                else {
                    continue;
                };
                let held = minutes.entry(name).or_default();
                if held
                    .get(&row.ts_ns)
                    .is_none_or(|(revision, _)| *revision < row.revision)
                {
                    held.insert(row.ts_ns, (row.revision, bar));
                }
            }
            for (name, held) in minutes {
                rest.insert(
                    name.to_owned(),
                    held.into_values().map(|(_, bar)| bar).collect(),
                );
            }
        }
        rest
    }

    /// KRX: the session's daily price limits of `instrument` at `now_ns`
    /// (review D-5-BAND) — `stock_data::order_price::kr_price_band` over the
    /// reference price `kr_reference_price`: the previous open session's
    /// completed D1 close times the price factor of the actions whose ex-date
    /// is today, knowable at `now_ns`. The planner clamps a buy to the upper
    /// one and hands the band to preflight check 10. `Err` = why there is
    /// none (`plan.rs`): [`super::plan::NO_FIXED_LIMIT`] outside KR,
    /// [`super::plan::NO_REFERENCE_CLOSE`] without that close (a gap the reference
    /// cannot be read across, a new listing), [`super::plan::CA_UNRESOLVED`] without
    /// a ledger or when the rule cannot state the reference (a merger, an
    /// action without its factor), [`super::plan::REFERENCE_INVALID`] when the
    /// arithmetic refuses — the planner then stamps the cause and neither
    /// clamps nor bands.
    fn price_band(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> std::result::Result<PriceBand, &'static str> {
        if market != MarketId::Kr {
            return Err(super::plan::NO_FIXED_LIMIT);
        }
        let today = stock_analysis::price_basis::bar_date(market, now_ns);
        let prior = self
            .bars
            .completed(instrument, Timeframe::D1)
            .filter(|bar| stock_analysis::price_basis::bar_date(market, bar.bar.ts_ns()) < today)
            .last()
            .ok_or(super::plan::NO_REFERENCE_CLOSE)?;
        let calendar = self.composition.boot.calendar(market);
        let today_date =
            stock_analysis::time::date_of(today).ok_or(super::plan::NO_REFERENCE_CLOSE)?;
        let previous = (1..=14)
            .filter_map(|back| today_date.checked_sub_days(chrono::Days::new(back)))
            .find(|day| calendar.is_open_day(*day) == Some(true))
            .ok_or(super::plan::NO_REFERENCE_CLOSE)?;
        let prior_date = stock_analysis::time::date_of(stock_analysis::price_basis::bar_date(
            market,
            prior.bar.ts_ns(),
        ))
        .ok_or(super::plan::NO_REFERENCE_CLOSE)?;
        if prior_date != previous {
            return Err(super::plan::NO_REFERENCE_CLOSE);
        }
        let actions = self
            .price_basis()
            .ex_day_actions(market, instrument, today, now_ns)
            .and_then(|actions| actions.ok())
            .ok_or(super::plan::CA_UNRESOLVED)?;
        let reference = stock_data::order_price::kr_reference_price(prior.bar.close(), &actions)
            .map_err(|_| super::plan::REFERENCE_INVALID)?
            .ok_or(super::plan::CA_UNRESOLVED)?;
        let (upper, lower) = stock_data::order_price::kr_limit_prices(reference)
            .map_err(|_| super::plan::REFERENCE_INVALID)?;
        Ok(PriceBand { lower, upper })
    }

    /// The concentration bucket of `instrument` at `now_ns`: its sector in
    /// the membership snapshot the §3-3 grade's sector axis reads
    /// (`derive_grade.rs` "The sector cross-section": KR the KIS sector
    /// master, US the NASDAQ screener) — `None` (`UNCLASSIFIED`) only when
    /// the snapshot does not classify it or none is knowable.
    fn sector_of(&self, market: MarketId, instrument: &str, now_ns: i64) -> Option<SectorId> {
        super::derive_grade::sector_of(self.grades.references(), market, instrument, now_ns)
            .and_then(|sector| SectorId::new(sector).ok())
    }

    /// The index `instrument`'s `rs_3m_vs_market_pp` is read against at `now_ns` (SB-56): in a
    /// market naming board benchmarks, its board's (`derive_grade::board_of`, as of the
    /// instant — `BOARD_UNKNOWN` without one, `BOARD_UNBENCHMARKED` for a board naming none,
    /// e.g. KONEX); elsewhere the market's benchmark (`INDEX_UNNAMED` without one).
    fn rs_index(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> std::result::Result<String, stock_features::score_inputs::Missing> {
        use stock_features::score_inputs::Missing;
        let unnamed = || Missing {
            code: "INDEX_UNNAMED",
            value: 1,
            detail: format!("no benchmark is named for {}", market.code()),
        };
        let derivation = self.derivation.as_ref().ok_or_else(unnamed)?;
        if !derivation.reads_boards(market) {
            return derivation
                .benchmark_of(market)
                .map(str::to_owned)
                .ok_or_else(unnamed);
        }
        let board =
            super::derive_grade::board_of(self.grades.references(), market, instrument, now_ns)
                .ok_or_else(|| Missing {
                    code: "BOARD_UNKNOWN",
                    value: 1,
                    detail: format!("{instrument}: no listing board as of the decision"),
                })?;
        derivation
            .board_benchmark(market, &board)
            .map(str::to_owned)
            .ok_or_else(|| Missing {
                code: "BOARD_UNBENCHMARKED",
                value: 1,
                detail: format!("{instrument}: board {board} names no benchmark"),
            })
    }

    /// The market value of every instrument `view`'s account holds (lead 46
    /// 2026-10-13: the capital base is the NAV, `STRATEGY.md` §1): its open
    /// lots' quantity at the mark — in the regular session (its auctions
    /// included) the newest print the runner applied, else the official close
    /// of the newest completed daily bar, outside it the newer of the two —
    /// at the account's money scale, rounded down. An instrument never priced
    /// is absent: the planner counts it at cost and says so
    /// (`CAPITAL_BASE_AT_COST`).
    fn marked_holdings(&self, view: &CapitalView, now_ns: i64) -> BTreeMap<String, MarkedHolding> {
        let intraday = matches!(
            self.composition
                .boot
                .calendar(view.market)
                .session_state(now_ns),
            Ok(SessionState::Regular | SessionState::OpenAuction | SessionState::CloseAuction)
        );
        let mut held: BTreeMap<String, (i128, u8)> = BTreeMap::new();
        for lot in self.manage.lots() {
            if lot.state().phase().is_terminal() || lot.account().account_id() != view.account_id {
                continue;
            }
            let qty = lot.state().qty();
            let entry = held
                .entry(lot.state().instrument_id().as_str().to_owned())
                .or_insert((0, qty.scale()));
            if entry.1 == qty.scale() {
                entry.0 += i128::from(qty.raw());
            }
        }
        let mut out = BTreeMap::new();
        for (instrument, (qty, qty_scale)) in held {
            if qty <= 0 {
                continue;
            }
            let print = self
                .marks
                .print(&instrument)
                .filter(|o| o.as_of_ns <= now_ns && o.price.raw() > 0);
            let close = self
                .bars
                .latest_completed(&instrument, Timeframe::D1)
                .and_then(|daily| Observation::daily(daily.bar, &daily.provenance))
                .filter(|o| o.as_of_ns <= now_ns);
            let chosen = match (print, close) {
                (Some(print), _) if intraday => Some(print),
                (Some(print), Some(close)) => Some(if print.as_of_ns > close.as_of_ns {
                    print
                } else {
                    close
                }),
                (print, close) => print.or(close),
            };
            let Some(mark) = chosen else {
                continue;
            };
            // qty × price at (qty scale + price scale), brought down to the
            // money scale.
            let raw = qty * i128::from(mark.price.raw());
            let from = u32::from(qty_scale) + u32::from(mark.price.scale());
            let to = u32::from(view.scale);
            let value = if from >= to {
                10_i128
                    .checked_pow(from - to)
                    .map(|factor| raw.div_euclid(factor))
            } else {
                10_i128
                    .checked_pow(to - from)
                    .and_then(|factor| raw.checked_mul(factor))
            };
            let Some(value) = value
                .and_then(|value| i64::try_from(value).ok())
                .and_then(|value| Money::new(value, view.scale).ok())
            else {
                continue;
            };
            out.insert(
                instrument,
                MarkedHolding {
                    value,
                    mark: mark.price,
                    source: mark.source.code(),
                    as_of_ns: mark.as_of_ns,
                },
            );
        }
        out
    }

    fn polled_of(&self, market: MarketId, instrument: &str, now_ns: i64) -> Vec<PolledFiling> {
        if disclosure::applies(market) {
            self.lake_inputs.polled_filings(instrument, now_ns)
        } else {
            // The US: the SEC 8-Ks, read by the same rules (owner D5, `disclosure.rs` "Markets").
            self.lake_inputs.sec_filings(instrument, now_ns)
        }
    }

    /// The feature layer's inputs of `instrument` at `now_ns` the gate table's state columns
    /// read (`AccountGates::sources`, an entry's `plan::GateInput::sources`): its quote and VI
    /// as the caller's quote reader answered them for its other facts, its last market event,
    /// its open estimate (FIX-1025 D5), its KRX designation, and its disclosures (`polled`, with
    /// the SEC receipts).
    fn gate_sources(
        &self,
        sources: &mut Sources,
        market: MarketId,
        instrument: &str,
        (quote, vi, polled): (Option<PreflightQuote>, Option<ViSource>, Vec<PolledFiling>),
        now_ns: i64,
    ) {
        if let Some(quote) = quote {
            sources.set_quote(
                market,
                instrument,
                QuoteObservation {
                    quality: quote.quality(),
                    as_of_ns: quote.as_of_ns(),
                },
            );
        }
        if let Some(at_ns) = self.market_events.get(instrument) {
            sources.set_market_event(market, instrument, *at_ns);
        }
        // FIX-1025 D5 · D6: the instrument's estimate of its regular open as the extended book
        // read it at its last refresh (KR the KRX opening call's expected price, the US the
        // pre-market's last traded minute) — or why none; its freshness is the reader's rule's.
        sources.set_open_estimate(
            market,
            instrument,
            self.extended.open_estimate(market, instrument, now_ns),
        );
        if market == MarketId::Kr {
            if let Some(vi) = vi {
                sources.set_vi(market, instrument, vi);
            }
            let today = local_datetime(now_ns, market_tz(market)).date_naive();
            sources.set_designation(
                market,
                instrument,
                self.lake_inputs
                    .designation_source(instrument, now_ns, today),
            );
        }
        sources.set_disclosures(
            market,
            instrument,
            disclosure::disclosure_source(
                self.derivation.as_ref().map(Derivation::acc_inputs),
                polled,
                &self.receipts_of(market, instrument, now_ns),
                market,
                instrument,
                now_ns,
            ),
        );
    }

    /// The account's part of the gate table's feature inputs (`AccountGates::sources`, an
    /// entry's `plan::GateInput::sources`): the quote age limit, the broker truth rows when the
    /// view was read with them, and the market's sessions back to `oldest_ns` (the management
    /// gates' oldest minute; `None` = the last session before today and today).
    fn account_sources(
        &self,
        sources: &mut Sources,
        market: MarketId,
        view: &CapitalView,
        (quote_max_age_ns, oldest_ns): (i64, Option<i64>),
        now_ns: i64,
    ) {
        sources.set_quote_max_age_ns(quote_max_age_ns);
        if let Some(truth) = &view.broker_truth {
            sources.set_broker_truth(truth.iter().map(|(instrument, stamp)| {
                (
                    market,
                    instrument.clone(),
                    TruthStamp {
                        state: stamp.state.clone(),
                        observed_ns: stamp.observed_at_ns,
                        valid_until_ns: stamp.valid_until_ns,
                    },
                )
            }));
        }
        sources.set_sessions(
            market,
            feature_sessions(
                self.composition.boot.calendar(market),
                market,
                now_ns,
                oldest_ns,
            ),
        );
    }

    /// The SEC fetch receipts of `instrument` (US, SB-54) — what the A11 window's "clear" needs
    /// in the US; none in KR.
    fn receipts_of(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Vec<super::runner_inputs::SecReceipt> {
        if disclosure::applies(market) {
            Vec::new()
        } else {
            self.lake_inputs.sec_receipts(instrument, now_ns)
        }
    }

    /// `STRATEGY.md` §9: the macro event window of `market` at `now_ns`
    /// (`runner_inputs.rs`, the schedule known then); a schedule that cannot
    /// be read is not ready, never inactive.
    fn macro_dial(&self, market: MarketId, now_ns: i64) -> MacroDial {
        match self.lake_inputs.macro_window(market, now_ns) {
            Ok(MacroWindow::Active { .. }) => MacroDial::Active,
            Ok(MacroWindow::Inactive) => MacroDial::Inactive,
            Ok(MacroWindow::NotReady { .. }) | Err(_) => MacroDial::NotReady,
        }
    }

    /// `STRATEGY.md` §2 종목 상태 · §5-1 A16 for new risk on `instrument` at
    /// `now_ns`: its `kr_status` observation of the decision's date
    /// (`runner_inputs.rs` — the pre-open run, or a later intraday one); the
    /// US has no designation source and is not judged.
    fn designation_gate(&self, market: MarketId, instrument: &str, now_ns: i64) -> DesignationGate {
        if market != MarketId::Kr {
            return DesignationGate::NotApplicable;
        }
        let today = local_datetime(now_ns, market_tz(market)).date_naive();
        designation_of(self.lake_inputs.designation(instrument, now_ns, today))
    }

    /// The `STRATEGY.md` §5-3 sizing axes' inputs of `instrument` at `now_ns`
    /// (`plan.rs` "Sizing"): KR the regime label and realized volatility of its board's
    /// index ([`Runner::instrument_regime`]; the KOSPI benchmark — the legacy KOSPI feed the
    /// entry sized on — where no boards are named, `forecast_inputs.rs`) —, US those of the
    /// regime basis the
    /// instrument's sector picks (`regime_basis.rs`, 대표님 2026-10-06), with
    /// the basis stated; and the instrument's daily RSI(14) of the legacy
    /// indicator feed.
    fn sizing_context(
        &self,
        market: MarketId,
        instrument: &str,
        price_scale: u8,
        now_ns: i64,
    ) -> SizingContext {
        let regime = if market == MarketId::Kr {
            self.instrument_regime(MarketId::Kr, instrument, now_ns)
        } else {
            None
        };
        let rsi_14 =
            indicator_rsi(&self.bars, instrument, market, price_scale, now_ns).map(Statistic);
        if market == MarketId::Us {
            // The instrument's regime basis by its NASDAQ sector
            // (`regime_basis.rs`); no table, none — both axes not ready.
            return match self.us_basis(instrument, now_ns) {
                Some(read) => SizingContext {
                    regime: read.regime,
                    realized_vol_annual_pct: read.realized_vol_annual_pct.map(Statistic),
                    rsi_14,
                    basis: Some(read.evidence),
                },
                None => SizingContext {
                    rsi_14,
                    ..SizingContext::default()
                },
            };
        }
        SizingContext {
            regime: regime.and_then(|reading| reading.trend),
            realized_vol_annual_pct: regime
                .and_then(|reading| reading.realized_vol_annual_pct)
                .map(Statistic),
            rsi_14,
            basis: (market == MarketId::Kr)
                .then(|| self.kr_basis(instrument, now_ns))
                .flatten(),
        }
    }

    /// The regime basis the §5-3 `vol` (and, US, `regime`) axes of
    /// `instrument` read at `now_ns`, as the capital link states it
    /// (`plan.rs` [`BasisEvidence`]); `None` = none is stated — no table, or
    /// no KR benchmark — and the `vol` axis is not ready.
    pub fn sizing_basis(
        &self,
        market: MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Option<BasisEvidence> {
        match market {
            MarketId::Kr => self.kr_basis(instrument, now_ns),
            MarketId::Us => self.us_basis(instrument, now_ns).map(|read| read.evidence),
        }
    }

    /// A US instrument's regime basis at `now_ns`: the one its NASDAQ sector
    /// picks (`regime_basis.rs`); `None` without a table.
    fn us_basis(&self, instrument: &str, now_ns: i64) -> Option<BasisRead> {
        let sector = super::derive_grade::sector_of(
            self.grades.references(),
            MarketId::Us,
            instrument,
            now_ns,
        );
        self.regime_basis.read(
            sector.as_deref(),
            self.composition.boot.calendar(MarketId::Us),
            now_ns,
        )
    }

    /// The KR regime basis of `instrument` at `now_ns` (`regime_basis.rs`): its board's index
    /// ([`Runner::regime_index`] — the KR benchmark where no boards are named), read as a basis
    /// (`forecast_inputs::benchmark_basis` — the window behind [`Runner::instrument_regime`],
    /// whose label and volatility the axes read), with the table's target for it. `None`
    /// without a table or a benchmark, or with no index known for the instrument (its board
    /// not stated — the cause is its `REGIME.COMPOSITE` fact's and its relative strength's):
    /// the KR `vol` axis is then not ready, never read on KOSPI in its place. A table that does
    /// not name the index as a KR basis states no target for it (`deploy init` refuses that).
    fn kr_basis(&self, instrument: &str, now_ns: i64) -> Option<BasisEvidence> {
        let table = self.regime_basis.table()?;
        self.derivation.as_ref()?.benchmark_of(MarketId::Kr)?;
        let (index, _) = self.regime_index(MarketId::Kr, instrument, now_ns).ok()?;
        let benchmark = index.as_str();
        let calendar = self.composition.boot.calendar(MarketId::Kr);
        let (bars, as_of, not_ready) =
            match benchmark_basis(&self.bars, benchmark, calendar, now_ns) {
                Ok(reading) => (reading.bars, Some(reading.as_of), None),
                Err(WindowRefusal::Insufficient { bars }) => {
                    (bars, None, Some(BasisNotReady::Insufficient))
                }
                Err(WindowRefusal::Stale { bars, newest }) => {
                    (bars, Some(newest), Some(BasisNotReady::Stale))
                }
                Err(WindowRefusal::Refused { bars, .. }) => {
                    (bars, None, Some(BasisNotReady::Refused))
                }
            };
        let target = table
            .is_kr_basis(benchmark)
            .then(|| table.vol_target_annual_pct(benchmark))
            .flatten();
        Some(BasisEvidence {
            basis: benchmark.to_owned(),
            sector: BasisSector::Market,
            bars,
            as_of,
            vol_target_annual_pct: target.map(Statistic),
            not_ready,
        })
    }

    /// The `STRATEGY.md` §6 participation denominator of `instrument` at
    /// `now_ns` at money scale `scale` (= its price scale): the legacy
    /// 20-session average traded value (`forecast_inputs::indicator_adv`),
    /// floored to the scale — never above it; `None` when it cannot be known
    /// (not clipped, stamped `adv_absent`).
    fn adv_turnover(
        &self,
        market: MarketId,
        instrument: &str,
        scale: u8,
        now_ns: i64,
    ) -> Option<Money> {
        let adv = indicator_adv(
            &self.bars,
            self.grades.daily_values(),
            instrument,
            market,
            scale,
            now_ns,
        )?;
        let unit = 10_f64.powi(i32::from(scale));
        let raw = (adv * unit).floor();
        #[allow(clippy::cast_possible_truncation)]
        let raw = (raw.is_finite() && raw > 0.0 && raw < 9.0e18).then_some(raw as i64)?;
        Money::new(raw, scale).ok()
    }

    /// The market's Shadow account: the one the scan's links go on and a
    /// candidate follows.
    fn account_of(&self, market: MarketId) -> Option<String> {
        self.accounts
            .iter()
            .find(|account| {
                account.key.market() == market && self.is_primary_account(account.key.account_id())
            })
            .map(|account| account.key.account_id().to_owned())
    }

    /// Before step ④'s first page — every stuck lot once a run, and a stuck lot again at each
    /// fresh broker answer of its pair ([`ManageRuntime::stuck_buy_intents_on_new_answer`]) —
    /// the latest reconciliation answer of each of `intents` (a buy order of a lot stuck on one
    /// its books could not state), applied again ([`ManageRuntime::restate_stuck`]): an answer
    /// an older build refused (2026-10-23 KR-PAPER-1 215200: a ladder leg's 2 shares) is taken by
    /// a build that can state it, or at the broker's holding when that is the lot's alone
    /// (2026-11-03 KR-PAPER-1 008930).
    fn restate_stuck(
        &mut self,
        host: &HostService,
        intents: &[String],
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<()> {
        let mut by_account: BTreeMap<String, Vec<ExecutionFact>> = BTreeMap::new();
        for intent in intents {
            if let Some(record) = host.latest_reconcile_of(intent)? {
                by_account
                    .entry(record.account_id.clone())
                    .or_default()
                    .push(execution_fact(&record));
            }
        }
        for facts in by_account.into_values() {
            let mut seq = self.seq;
            match self.manage.restate_stuck(&facts, &mut seq) {
                Ok(batch) => {
                    self.seq = seq;
                    self.absorb(batch, at, gathered, report);
                }
                Err(error) => report.refuse("manage.restate_stuck", error.code(), &error),
            }
        }
        Ok(())
    }

    /// Step ④: the next page of execution events into management, per
    /// account. Returns the cursor the page reached (committed only with the
    /// tick) and the lots a fill of the page belongs to.
    fn execution(
        &mut self,
        host: &HostService,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<(u64, BTreeSet<String>)> {
        // Every stuck lot once a run; a stuck lot again at each fresh broker answer of its pair
        // (2026-11-03: a lot stuck before the broker's holding could be read takes it then).
        let mut stuck = self.manage.stuck_buy_intents_on_new_answer();
        if !self.stuck_restated {
            stuck.extend(self.manage.stuck_buy_intents());
            self.stuck_restated = true;
        }
        if !stuck.is_empty() {
            stuck.sort();
            stuck.dedup();
            self.restate_stuck(host, &stuck, at, gathered, report)?;
        }
        // O-24b: once a run, a refused leg order a lot did not keep the refusal of (refused before
        // lots kept them) has it read from the ledger, so its next session can re-arm it when the
        // refusal was of the moment (`leg_rearms`).
        if !self.leg_refusals_read {
            for intent in self.manage.refused_legs_unread() {
                if let Some(refusal) = host.latest_refusal_of(&intent)? {
                    self.manage.note_leg_refusal(&intent, &refusal);
                }
            }
            self.leg_refusals_read = true;
        }
        let page = host.execution_events_after(self.execution_cursor, EXECUTION_PAGE)?;
        let Some(last) = page.last().map(|record| record.causal_seq) else {
            return Ok((self.execution_cursor, BTreeSet::new()));
        };
        let mut filled = BTreeSet::new();
        for record in &page {
            if matches!(record.event, OrderEvent::Fill { .. })
                && let Some(lot) = self.lot_of_intent(&record.intent_id)
            {
                filled.insert(lot);
            }
        }
        let accounts: Vec<String> = self
            .accounts
            .iter()
            .map(|account| account.key.account_id().to_owned())
            .collect();
        let mut complete = true;
        for account in &accounts {
            let facts: Vec<ExecutionFact> = page
                .iter()
                .filter(|record| &record.account_id == account)
                .map(execution_fact)
                .collect();
            if facts.is_empty() {
                continue;
            }
            let mut seq = self.seq;
            match self.manage.on_execution(&facts, &mut seq) {
                Ok(batch) => {
                    self.seq = seq;
                    self.absorb(batch, at, gathered, report);
                }
                Err(error) => {
                    complete = false;
                    report.refuse("manage.on_execution", error.code(), &error);
                }
            }
        }
        for record in &page {
            if !accounts.contains(&record.account_id) && !report.unowned.contains(&record.intent_id)
            {
                report.unowned.push(record.intent_id.clone());
            }
        }
        // A page one account could not apply is read again: its lots skip
        // what they applied, and nothing is lost behind a refusal.
        let cursor = if complete {
            last
        } else {
            self.execution_cursor
        };
        Ok((cursor, filled))
    }

    /// The lot an intent belongs to: its entry, a planned add (a starter
    /// lot's main entry or leg) or a sell it issued.
    fn lot_of_intent(&self, intent_id: &str) -> Option<String> {
        self.manage
            .lots()
            .find(|lot| {
                lot.memory().entry_intent() == intent_id
                    || lot.memory().owns_buy(intent_id)
                    || lot.memory().exit_cause(intent_id).is_some()
            })
            .map(|lot| lot.position_id().to_owned())
    }

    /// One management batch into the tick: each plan goes out under the account of the lot that
    /// decided it (its intents name it) — one call may decide for the lots of several accounts of
    /// a market.
    fn absorb(
        &mut self,
        batch: ManageBatch,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) {
        gathered.lot_notes.extend(batch.notes.iter().cloned());
        for output in batch.outputs {
            match output {
                ManageOutput::Plan {
                    position_id, plan, ..
                } => {
                    gathered.planned_lots.insert(position_id);
                    gathered.exits.push(*plan);
                }
                ManageOutput::Cancel {
                    intent_id, reason, ..
                } => gathered.cancels.push(CancelRequest {
                    intent_id,
                    reason: reason.code().to_owned(),
                }),
                ManageOutput::Held {
                    position_id,
                    cause,
                    reason,
                    detail,
                    evidence,
                } => {
                    report.holds += 1;
                    match self.hold_record(
                        &position_id,
                        cause,
                        reason.code(),
                        detail.as_deref(),
                        &evidence,
                        at.decision_at_ns(),
                        gathered,
                    ) {
                        Some(record) => gathered.holds.push(record),
                        None => report.refuse(
                            "manage.held",
                            "HOLD_LOT_UNKNOWN",
                            format!(
                                "{position_id}: {} {} names no managed lot",
                                cause.code(),
                                reason.code()
                            ),
                        ),
                    }
                    // An escalation is the hold that carries its evidence.
                    if let Some(detail) = detail {
                        report.escalations.push(Escalation {
                            position_id,
                            cause,
                            reason,
                            detail,
                        });
                    }
                }
                ManageOutput::Recorded {
                    position_id,
                    cause,
                    code,
                    detail,
                    intent_id,
                } => {
                    // `code` is the reason registry's text form (`CODE` or `CODE{name=value,…}`,
                    // e.g. `UNKNOWN_PASSED{row=…,atom=…,cause=…}`); the record's reason is the
                    // code alone (`manage_hold_record.reason`: 1–64 of A–Z, 0–9, `_`) and its
                    // arguments go in the detail object as `args`.
                    let (reason, args) = Self::registry_parts(&code);
                    match self.hold_record(
                        &position_id,
                        cause,
                        reason,
                        detail.as_deref(),
                        &HoldEvidence {
                            intent_id,
                            ..HoldEvidence::default()
                        },
                        at.decision_at_ns(),
                        gathered,
                    ) {
                        Some(mut record) => {
                            if !args.is_empty()
                                && let Some(object) = record.detail.as_object_mut()
                            {
                                object.insert("args".to_owned(), args.into());
                            }
                            gathered.holds.push(record);
                        }
                        None => report.refuse(
                            "manage.recorded",
                            "HOLD_LOT_UNKNOWN",
                            format!(
                                "{position_id}: {} {code} names no managed lot",
                                cause.code()
                            ),
                        ),
                    }
                }
                // A person's lot never moves a scan candidate (`human.rs`, "A person's lot"): its
                // `CMD-` candidate is in no registry.
                ManageOutput::Candidate(candidate_move)
                    if candidate_move.candidate().strategy_id() == super::human::HUMAN_MANUAL => {}
                ManageOutput::Candidate(CandidateMove::Active { candidate }) => {
                    if let Err(error) = self.scan.mark_active(&candidate, at) {
                        report.refuse("scan.mark_active", error.code(), &error);
                    }
                }
                ManageOutput::Candidate(CandidateMove::Released { candidate, reason }) => {
                    if let Err(error) = self.scan.release_order(&candidate, reason, at) {
                        report.refuse("scan.release_order", error.code(), &error);
                    }
                }
                ManageOutput::Candidate(CandidateMove::Ordered {
                    candidate,
                    intent_id,
                }) => {
                    if let Err(error) = self.scan.mark_ordered(&candidate, &intent_id, at) {
                        report.refuse("scan.mark_ordered", error.code(), &error);
                    }
                }
                ManageOutput::Candidate(CandidateMove::TriggerReleased { candidate, reason }) => {
                    if let Err(error) = self.scan.release_trigger(&candidate, reason, at) {
                        report.refuse("scan.release_trigger", error.code(), &error);
                    }
                }
                // §4-1: an invalidated scenario's candidate closes, under the
                // registry's usual cooldown; one closed already stays closed.
                ManageOutput::Candidate(CandidateMove::Invalidated { candidate, cause }) => {
                    let open = self
                        .scan
                        .candidates()
                        .get(&candidate)
                        .is_some_and(|record| record.is_open());
                    if !open {
                        continue;
                    }
                    match self.scan.close_candidate(
                        &candidate,
                        CandidateTerminalReason::ThesisInvalidated,
                        at,
                    ) {
                        Ok(ScanOutput::CandidateClosed {
                            id,
                            why,
                            mut evidence_refs,
                        }) => {
                            evidence_refs.push(format!("close_code:{cause}"));
                            report.scan_outputs += 1;
                            report.candidates_closed.push(ClosedCandidate {
                                candidate_id: id,
                                why,
                                evidence_refs,
                            });
                        }
                        Ok(_) => {}
                        Err(error) => report.refuse("scan.close_candidate", error.code(), &error),
                    }
                }
                // Review C X1: the candidate's lot bought and has closed, so the
                // candidate ends `LOT_CLOSED`; one closed already stays closed.
                ManageOutput::Candidate(CandidateMove::LotClosed {
                    candidate,
                    position_id,
                }) => {
                    let open = self
                        .scan
                        .candidates()
                        .get(&candidate)
                        .is_some_and(|record| record.is_open());
                    if !open {
                        continue;
                    }
                    match self.scan.close_candidate(
                        &candidate,
                        CandidateTerminalReason::LotClosed,
                        at,
                    ) {
                        Ok(ScanOutput::CandidateClosed {
                            id,
                            why,
                            mut evidence_refs,
                        }) => {
                            evidence_refs.push(format!("lot_closed:{position_id}"));
                            report.scan_outputs += 1;
                            report.candidates_closed.push(ClosedCandidate {
                                candidate_id: id,
                                why,
                                evidence_refs,
                            });
                        }
                        Ok(_) => {}
                        Err(error) => report.refuse("scan.close_candidate", error.code(), &error),
                    }
                }
                ManageOutput::Closed { position_id } => report.closed.push(position_id),
                ManageOutput::Focus(note) => report.focus.push(note),
            }
        }
        gathered.positions.extend(batch.changed);
        for intent in batch.unowned {
            if !report.unowned.contains(&intent) {
                report.unowned.push(intent);
            }
        }
    }

    /// Step ⑤'s inputs: what a refused tick applied, then what the producers
    /// have due now.
    fn decision_inputs(
        &mut self,
        views: &[TruthView],
        at: Pit4,
        report: &mut TickReport,
    ) -> Result<Injected> {
        let mut injected = match self.pending.clone() {
            Some(pending) => pending.into_kernel()?,
            None => Injected::default(),
        };
        // Each market's ranking lists, restricted to its universe the §2 gates
        // judge (a member outside it would pass ungated: the gates read the
        // runner's markets).
        let mut books: Vec<(MarketId, super::ranks::RankBook)> = Vec::new();
        // The parts on the wall clock (`wall.tick.decision_inputs.*`).
        let mut wall = std::time::Instant::now();
        for market in [MarketId::Kr, MarketId::Us] {
            let mut book = self.quotes.ranks(market, at.decision_at_ns());
            let outside_universe = {
                let universe: BTreeSet<&str> = universe_of(
                    &self.sources,
                    &self.markets,
                    self.derivation.as_ref(),
                    market,
                )
                .into_iter()
                .collect();
                let markets = &self.markets;
                let dropped = book.retain_members(|instrument| {
                    universe.contains(instrument) && markets.get(instrument) == Some(&market)
                });
                let feeds: Vec<super::ranks::DailyFeedRead<'_>> = self
                    .sources
                    .values()
                    .filter_map(|slot| slot.daily.as_ref())
                    .filter(|daily| daily.feed.market == market)
                    .map(|daily| super::ranks::DailyFeedRead {
                        route: &daily.feed.route,
                        partition: &daily.partition,
                        generation: daily.generation,
                        instruments: &daily.feed.instruments,
                    })
                    .collect();
                dropped
                    .iter()
                    .map(|instrument| {
                        super::ranks::outside_cause(
                            instrument,
                            market,
                            self.is_benchmark(instrument),
                            markets.get(instrument.as_str()).copied(),
                            &feeds,
                            self.universe_refresh
                                .as_ref()
                                .and_then(|refresh| refresh.as_of.get(market.code()).copied()),
                        )
                    })
                    .collect()
            };
            let held = self.rank_snapshot_ns.entry(market.code()).or_default();
            if book.snapshot_ns != *held {
                *held = book.snapshot_ns;
                report.ranks.push(RankReading {
                    market,
                    book: book.clone(),
                    outside_universe,
                });
            }
            books.push((market, book));
        }
        wall_mark(&mut wall, report, "wall.tick.decision_inputs.ranks");
        let rest = self.rest_minutes(at.decision_at_ns());
        let seeds = self.catalyst_seeds(at.decision_at_ns());
        let injected_ranks = self.inputs.on_views_momentum(
            views,
            &self.bars,
            &self.scan,
            at,
            self.grades.price_basis(),
            &books,
            &rest,
            &seeds,
        );
        wall_mark(&mut wall, report, "wall.tick.decision_inputs.momentum");
        for (market, book) in books {
            match market {
                MarketId::Kr => self.rank_book = book,
                MarketId::Us => self.us_rank_book = book,
            }
        }
        // The watch list's names through the §2 gates, before the HOT demand is built.
        self.judge_watch(at.decision_at_ns(), report);
        wall_mark(&mut wall, report, "wall.tick.decision_inputs.watch");
        // The sector indexes (SB-64; KR industry indexes, US index ETFs), read at the same
        // instant as the lists.
        self.sector_index_book = self
            .quotes
            .sector_indexes(MarketId::Kr, at.decision_at_ns());
        self.us_sector_index_book = self
            .quotes
            .sector_indexes(MarketId::Us, at.decision_at_ns());
        wall_mark(&mut wall, report, "wall.tick.decision_inputs.sectors");
        match injected_ranks {
            Ok(mut fresh) => {
                let faults = std::mem::take(&mut fresh.discovery_faults);
                self.note_discovery_faults(faults, at, report);
                self.gate_kr_discoveries(&mut fresh, at, report);
                self.gate_us_discoveries(&mut fresh, at, report);
                injected.extend(fresh);
            }
            Err(error) => report.refuse("decision_inputs", "PRODUCER_REFUSED", &error),
        }
        wall_mark(&mut wall, report, "wall.tick.decision_inputs.gates");
        Ok(injected)
    }

    /// Reports each discovery fault `(scope, code)` once per session
    /// ([`TickReport::discovery_faults`]); the detail is the first one seen.
    fn note_discovery_faults(
        &mut self,
        faults: Vec<super::discovery::PlanFault>,
        at: Pit4,
        report: &mut TickReport,
    ) {
        let day = local_datetime(at.decision_at_ns(), market_tz(MarketId::Kr)).date_naive();
        let (seen_day, seen) = &mut self.discovery_faults_seen;
        if *seen_day != Some(day) {
            *seen_day = Some(day);
            seen.clear();
        }
        for fault in faults {
            if seen.insert((fault.scope.clone(), fault.code)) {
                report.discovery_faults.push(fault);
            }
        }
    }

    /// `STRATEGY.md` §2: each KR discovery the producers signal now is kept
    /// only for an instrument of the KR universe at the decision instant
    /// (`universe_gate.rs`: market cap, the recalibrated liquidity floor, no
    /// HARD designation); one left out is reported with why
    /// ([`TickReport::universe_excluded`]) and never becomes a candidate.
    fn gate_kr_discoveries(&mut self, fresh: &mut Injected, at: Pit4, report: &mut TickReport) {
        let kr = |markets: &BTreeMap<String, MarketId>, signal: &DiscoverySignal| {
            markets.get(signal.instrument_id().as_str()) == Some(&MarketId::Kr)
        };
        if !fresh
            .signals
            .iter()
            .any(|(signal, _)| kr(&self.markets, signal))
        {
            return;
        }
        let at_ns = at.decision_at_ns();
        let universe = universe_of(
            &self.sources,
            &self.markets,
            self.derivation.as_ref(),
            MarketId::Kr,
        );
        let inputs = GateInputs {
            bars: &self.bars,
            refs: self.grades.references(),
            lake: &self.lake_inputs,
            values: self.grades.daily_values(),
            calendar: self.composition.boot.calendar(MarketId::Kr),
            universe: &universe,
        };
        let mut kept = Vec::with_capacity(fresh.signals.len());
        for (signal, strategy) in std::mem::take(&mut fresh.signals) {
            if !kr(&self.markets, &signal) {
                kept.push((signal, strategy));
                continue;
            }
            let instrument = signal.instrument_id().as_str().to_owned();
            let Some(session) = completed_session(inputs.calendar, signal.at().occurred_at_ns())
            else {
                report.universe_excluded.push(UniverseExclusion {
                    instrument,
                    strategy,
                    session: local_datetime(signal.at().occurred_at_ns(), market_tz(MarketId::Kr))
                        .date_naive(),
                    code: "NOT_READY",
                    detail: "the calendar cannot place the detection's session".to_owned(),
                });
                continue;
            };
            match self
                .universe_gate
                .judge(&inputs, &instrument, session, at_ns)
            {
                Ok(sessions) => {
                    // FLOW-1018 §1-1 (T1.1): the junk filter, once the floors admit it.
                    let junk = junk_filter::judge_at(
                        inputs.lake,
                        MarketId::Kr,
                        &instrument,
                        (session, inputs.calendar),
                        at_ns,
                    );
                    report.junk_judged.push((
                        MarketId::Kr,
                        session,
                        instrument.clone(),
                        junk_filter::census_class(&junk),
                    ));
                    if let Some((code, detail)) = junk.exclusion() {
                        report.universe_excluded.push(UniverseExclusion {
                            instrument,
                            strategy,
                            session,
                            code,
                            detail,
                        });
                        continue;
                    }
                    report.universe_admitted.push(UniverseExclusion {
                        instrument,
                        strategy: strategy.clone(),
                        session,
                        code: "TURNOVER_MEAN_N",
                        detail: junk_filter::admitted_detail(
                            format!("TURNOVER_MEAN_N:{sessions}"),
                            &junk,
                        ),
                    });
                    kept.push((signal, strategy));
                }
                Err((code, detail)) => report.universe_excluded.push(UniverseExclusion {
                    instrument,
                    strategy,
                    session,
                    code,
                    detail,
                }),
            }
        }
        fresh.signals = kept;
        self.floors_set.extend(self.universe_gate.take_computed());
    }

    /// `STRATEGY.md` §2 US: each US discovery the producers signal now is
    /// kept only for an instrument at or above the US floors at the
    /// detection's session (`us_universe_gate.rs`: market cap 3억 USD, the
    /// 20-session average official traded value 1,000만 USD — the rule the
    /// deployment's universe file was built with, its average over the `n ≥ 5`
    /// sessions of a known value as KR's); one left out is reported with why
    /// ([`TickReport::universe_excluded`]) and never becomes a candidate, one
    /// kept with its `n` ([`TickReport::universe_admitted`]).
    fn gate_us_discoveries(&self, fresh: &mut Injected, at: Pit4, report: &mut TickReport) {
        let us = |markets: &BTreeMap<String, MarketId>, signal: &DiscoverySignal| {
            markets.get(signal.instrument_id().as_str()) == Some(&MarketId::Us)
        };
        if !fresh
            .signals
            .iter()
            .any(|(signal, _)| us(&self.markets, signal))
        {
            return;
        }
        let at_ns = at.decision_at_ns();
        let calendar = self.composition.boot.calendar(MarketId::Us);
        let refs = self.grades.references();
        let mut kept = Vec::with_capacity(fresh.signals.len());
        for (signal, strategy) in std::mem::take(&mut fresh.signals) {
            if !us(&self.markets, &signal) {
                kept.push((signal, strategy));
                continue;
            }
            let instrument = signal.instrument_id().as_str().to_owned();
            let Some(session) = completed_session(calendar, signal.at().occurred_at_ns()) else {
                report.universe_excluded.push(UniverseExclusion {
                    instrument,
                    strategy,
                    session: local_datetime(signal.at().occurred_at_ns(), market_tz(MarketId::Us))
                        .date_naive(),
                    code: "NOT_READY",
                    detail: "the calendar cannot place the detection's session".to_owned(),
                });
                continue;
            };
            let reading = us_universe_gate::judge(
                &self.bars,
                refs,
                self.grades.daily_values(),
                calendar,
                &instrument,
                session,
                at_ns,
            );
            match us_universe_gate::exclusion_code(reading.verdict) {
                None => {
                    // FLOW-1018 §1-1 (T1.1): the junk filter, once the floors admit it.
                    let junk = junk_filter::judge_at(
                        &self.lake_inputs,
                        MarketId::Us,
                        &instrument,
                        (session, calendar),
                        at_ns,
                    );
                    report.junk_judged.push((
                        MarketId::Us,
                        session,
                        instrument.clone(),
                        junk_filter::census_class(&junk),
                    ));
                    if let Some((code, detail)) = junk.exclusion() {
                        report.universe_excluded.push(UniverseExclusion {
                            instrument,
                            strategy,
                            session,
                            code,
                            detail,
                        });
                        continue;
                    }
                    // Judged on the mean of `n` sessions, as KR states it.
                    report.universe_admitted.push(UniverseExclusion {
                        instrument,
                        strategy: strategy.clone(),
                        session,
                        code: "TURNOVER_MEAN_N",
                        detail: junk_filter::admitted_detail(
                            format!("TURNOVER_MEAN_N:{}", reading.known_sessions()),
                            &junk,
                        ),
                    });
                    kept.push((signal, strategy));
                }
                Some(code) => report.universe_excluded.push(UniverseExclusion {
                    instrument,
                    strategy,
                    session,
                    code,
                    detail: us_universe_gate::detail(&reading, session),
                }),
            }
        }
        fresh.signals = kept;
    }

    /// Applies the decision inputs to the scan: signals, Families, scenarios,
    /// closes — a close with its producer's code as its evidence.
    fn apply_injected(
        &mut self,
        injected: Injected,
        at: Pit4,
        gathered: &mut Gathered,
        drafts: &mut Vec<EntryIntentDraft>,
        report: &mut TickReport,
    ) {
        for (signal, strategy) in injected.signals {
            match self.scan.on_signal(signal, &strategy) {
                Ok(outputs) => {
                    self.scan_outputs(outputs, at.decision_at_ns(), gathered, drafts, report);
                }
                Err(error) => report.refuse("scan.on_signal", error.code(), &error),
            }
        }
        for fact in injected.families {
            match self.scan.on_family(&fact.instrument, fact.family, fact.at) {
                Ok(()) => {
                    self.families
                        .insert(fact.instrument.as_str().to_owned(), fact.clone());
                    gathered
                        .families
                        .retain(|held| held.instrument != fact.instrument);
                    gathered.families.push(fact);
                }
                Err(error) => report.refuse("scan.on_family", error.code(), &error),
            }
        }
        for (candidate, facts, attach_at) in injected.scenario_facts {
            match self.scan.on_scenario_facts(&candidate, facts, attach_at) {
                Ok(super::scan::ScenarioAttach::Attached(_)) => {
                    // STR-32 WP3 (a): the V2 factory's decisions, said once.
                    report.scenario_notes.extend(
                        injected
                            .scenario_notes
                            .iter()
                            .filter(|note| note.candidate == candidate)
                            .cloned(),
                    );
                }
                Ok(_) => {}
                Err(error) => report.refuse("scan.on_scenario_facts", error.code(), &error),
            }
        }
        // TRADING-PIPELINE §7-3: a revision applies after the tick's attaches, its
        // factory note said once — as an attach's.
        for (candidate, facts, revise_at) in injected.scenario_revisions {
            match self.scan.on_scenario_revision(&candidate, facts, revise_at) {
                Ok(super::scan::ScenarioAttach::Attached(_)) => {
                    let revised: Vec<_> = injected
                        .scenario_notes
                        .iter()
                        .filter(|note| {
                            note.candidate == candidate && note.detail.contains(" revision=")
                        })
                        .cloned()
                        .collect();
                    // FIX-1025 E10: the revision's instant, an alert row (the scenario history
                    // keeps no instant).
                    for note in &revised {
                        let revision = revision_number(&note.detail);
                        if let Some(event) = self.alert_event(
                            "SCENARIO_REVISED",
                            &candidate,
                            revise_at.decision_at_ns(),
                            note.code.to_owned(),
                            serde_json::json!({"revision": revision, "words": note.detail}),
                        ) {
                            gathered.alerts.push(event);
                        }
                    }
                    report.scenario_notes.extend(revised);
                }
                Ok(_) => {}
                Err(error) => report.refuse("scan.on_scenario_revision", error.code(), &error),
            }
        }
        // `discovery/scenario.rs` "A restated basis": each restated bar revision a ready
        // candidate's first scenario was rebuilt on is composed once a boot.
        for (candidate, bar) in injected.basis_composed {
            self.scan.note_basis_composed(candidate, bar);
        }
        for (candidate, why, code) in injected.closes {
            if code.trim().is_empty() {
                report.refuse(
                    "scan.close_candidate",
                    "CLOSE_CODE_MISSING",
                    format!("{candidate}: a close states why"),
                );
                continue;
            }
            match self.scan.close_candidate(&candidate, why, at) {
                Ok(ScanOutput::CandidateClosed {
                    id,
                    why,
                    mut evidence_refs,
                }) => {
                    evidence_refs.push(format!("close_code:{code}"));
                    let closed = ScanOutput::CandidateClosed {
                        id,
                        why,
                        evidence_refs,
                    };
                    self.scan_outputs(vec![closed], at.decision_at_ns(), gathered, drafts, report);
                }
                Ok(output) => {
                    self.scan_outputs(vec![output], at.decision_at_ns(), gathered, drafts, report);
                }
                Err(error) => report.refuse("scan.close_candidate", error.code(), &error),
            }
        }
    }

    /// Sorts the scan's outputs of the tick at `at_ns` into the tick.
    fn scan_outputs(
        &self,
        outputs: Vec<ScanOutput>,
        at_ns: i64,
        gathered: &mut Gathered,
        drafts: &mut Vec<EntryIntentDraft>,
        report: &mut TickReport,
    ) {
        report.scan_outputs += outputs.len();
        for output in outputs {
            match output {
                ScanOutput::NoTrade(row) => gathered.no_trades.push(self.with_lane_cause(*row)),
                // No decision tape is kept (generation 29): the arm's instant is an alert row
                // (FIX-1025 E10) — the entry's WATCH → ARMED, its promotion onto today's list.
                ScanOutput::Armed { candidate_id, .. } => {
                    if self.account_of_candidate(&candidate_id).is_none() {
                        report.refuse(
                            "scan",
                            "NO_ACCOUNT",
                            format!("no account trades {candidate_id}'s market"),
                        );
                    } else if let Some(event) = self.alert_event(
                        "CANDIDATE_ARMED",
                        &candidate_id,
                        at_ns,
                        candidate_id.strategy_id().to_owned(),
                        serde_json::json!({
                            "strategy": format!(
                                "{}@{}",
                                candidate_id.strategy_id(),
                                candidate_id.strategy_version()
                            ),
                        }),
                    ) {
                        gathered.alerts.push(event);
                    }
                }
                // §4-1 SCENARIO_WEAKENED: a report, never a close.
                ScanOutput::Weakened { candidate_id, .. } => {
                    match self.account_of_candidate(&candidate_id) {
                        Some(_) => report.weakened.push(candidate_id),
                        None => report.refuse(
                            "scan",
                            "NO_ACCOUNT",
                            format!("no account trades {candidate_id}'s market"),
                        ),
                    }
                }
                // The trigger is a decision whatever capital makes of it: its
                // three links go on the tape, and the planner's hang under
                // them.
                ScanOutput::EntryIntent(draft) => {
                    match self.account_of_candidate(&draft.candidate_id) {
                        Some(_) => drafts.push(*draft),
                        None => report.refuse(
                            "scan",
                            "NO_ACCOUNT",
                            format!("no account trades {}'s market", draft.candidate_id),
                        ),
                    }
                }
                ScanOutput::CandidateClosed {
                    id,
                    why,
                    evidence_refs,
                } => report.candidates_closed.push(ClosedCandidate {
                    candidate_id: id,
                    why,
                    evidence_refs,
                }),
                ScanOutput::PackageNotReady { strategy_id, error } => {
                    report.refuse(
                        "scan",
                        "PACKAGE_NOT_READY",
                        format!("{strategy_id}: {error}"),
                    );
                }
            }
        }
    }

    fn account_of_candidate(&self, candidate: &CandidateId) -> Option<String> {
        let market = self.markets.get(candidate.instrument_id())?;
        self.account_of(*market)
    }

    /// Step ⑦: one planner batch per account over the tick's triggers, held
    /// to the room management's frames left on the account's link ([`Rooms`],
    /// `PlanInput::frame_budget`: the planner refuses what does not fit
    /// `OUTBOX_BACKPRESSURE`) — a live account's the live link's, so a full
    /// live outbox refuses its entries and never the tick (§9-5); each
    /// granted plan opens its lot in the same tick.
    ///
    /// Every account of the draft's market plans it — the Shadow account
    /// first, then each paper account on its own ledger, against the
    /// candidates as the scan left them (`entries.triggered`), and only for an
    /// instrument on its tradable list while its new risk is ready (module
    /// doc, "Paper accounts"). A paper account's batch moves no candidate and
    /// commits no no-trade row: what it refused is reported
    /// ([`TickReport::account_notes`]).
    #[allow(clippy::too_many_arguments)]
    fn plan_entries(
        &mut self,
        entries: &Entries<'_>,
        views: &[TruthView],
        reads: &[AccountRead],
        rooms: Rooms,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
        mid: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        let last = last_views(views);
        let now_ns = at.decision_at_ns();
        let mut rooms = rooms;
        // The held triggers a Shadow batch judged this tick (`hold_for_truth`).
        let mut judged_holds: BTreeSet<String> = BTreeSet::new();
        // `tick.plan.entries`' parts over every account (`Runner::tick`'s `tick.plan.*`):
        // the drafts' facts, the starters, the one arbitration, the rest.
        let mut spent_ns = [0_u128; 4];
        let mut part = std::time::Instant::now();
        let mut lap = |slot: usize, spent: &mut [u128; 4]| {
            spent[slot] += part.elapsed().as_nanos();
            part = std::time::Instant::now();
        };
        for read in reads {
            mid()?;
            lap(3, &mut spent_ns);
            let account = read.key.account_id().to_owned();
            let market = read.key.market();
            let shadow = read.is_shadow();
            // The market's primary account moves the candidates (Shadow's role until 10-21).
            let follows = read.primary;
            let suffix = account_suffix(&account, read.mode);
            let mut mine: Vec<EntryIntentDraft> = Vec::new();
            for draft in entries.drafts {
                let candidate = &draft.candidate_id;
                if self.markets.get(candidate.instrument_id()) != Some(&market)
                    || entries
                        .mains
                        .contains(&(account.clone(), candidate.as_str().to_owned()))
                {
                    continue;
                }
                // A pass draft is the accounts' it names (FIX-1021 A8, `runner/resting.rs`).
                if self
                    .pass_accounts
                    .get(draft.pin.entry_decision_id())
                    .is_some_and(|accounts| !accounts.contains(&account))
                {
                    continue;
                }
                // A trigger held for the Shadow account's broker truth since an
                // earlier tick (`hold_for_truth`) was a paper account's draft
                // at that tick already: judged once, never again — but for its own
                // lapsed-truth retry (RUNNER-LOOP-1020 A4; a pass draft's retry is
                // the planning pass's, `Runner::mark_pass_judged`).
                if !follows
                    && draft_decided_at(draft).is_some_and(|decided| decided < now_ns)
                    && !self
                        .paper_truth_lapsed
                        .get(&(account.clone(), candidate.as_str().to_owned()))
                        .is_some_and(|(since, _)| now_ns.saturating_sub(*since) < TRUTH_HOLD_NS)
                {
                    continue;
                }
                if !shadow
                    && read.new_risk.is_ok()
                    && !self.tradable(&account, candidate.instrument_id())
                {
                    report.account_note(
                        &account,
                        candidate,
                        "NOT_TRADABLE",
                        format!(
                            "{} is not on the account's tradable list",
                            candidate.instrument_id()
                        ),
                    );
                    continue;
                }
                mine.push(draft.clone());
            }
            // A paper account whose new risk is not ready plans nothing new:
            // its reason is the tick's (`TickReport::account_not_ready`).
            if read.new_risk.is_err() {
                continue;
            }
            // Management's planned adds of this tick reserve before any
            // entry: durable admission deducts them first (`commit_tick`
            // applies the exits' plans before the entries'). The account's
            // triggers and starters then share one snapshot (A7).
            // A person's entries placed this tick reserve before the planner's (§9-3).
            let view = spent(&spent(&read.view, &gathered.exits)?, &gathered.entries)?;
            let mut facts = PlanMarket {
                // FLOW-1018 §1-7 '구현 10-18 — 프로필': the account's rebuy watches in force — an
                // entry of the instrument whose E is not under the exit's price, or no support
                // setup's, is held (`g12r`).
                rebuy: self.manage.rebuy_gates(&account, &self.bars, now_ns),
                // 2026-10-28 (lead decision): the account's instruments a loss-cutting exit closed
                // a lot of this session or the last — no new entry of any strategy (`g12k`).
                cooldown: self.manage.cooldown_gates(
                    &account,
                    self.composition.boot.calendar(market),
                    now_ns,
                ),
                // FLOW-1018 §1-1 (T1.1, lead 10-18): the drafts' instruments the junk filter
                // holds for now — a candidate that turned junk after its discovery does not enter
                // (`g12j`).
                junk: self.junk_holds(
                    market,
                    mine.iter().map(|draft| draft.candidate_id.instrument_id()),
                    now_ns,
                ),
                ..PlanMarket::default()
            };
            // The gate table's inputs (`plan::GateInput::sources`): the account's, then
            // each instrument's, read where its facts are.
            let mut sources = Sources::default();
            self.account_sources(
                &mut sources,
                market,
                &view,
                (read.policy.quote_max_age_ns, None),
                now_ns,
            );
            for draft in &mine {
                let instrument = draft.candidate_id.instrument_id();
                // A trigger held for its broker truth (`hold_for_truth`) on a tick
                // that brings no view of its instrument: the view it was judged on.
                // Cloned out of the hold: a reference into self would outlive
                // instrument_facts' &mut self (E0502).
                let held_view: Option<TruthView> = self
                    .truth_holds
                    .get(draft.candidate_id.as_str())
                    .and_then(|hold| hold.view.clone())
                    .or_else(|| {
                        // A paper retry's own view (RUNNER-LOOP-1020 A4).
                        (!follows)
                            .then(|| {
                                self.paper_truth_lapsed
                                    .get(&(account.clone(), draft.candidate_id.as_str().to_owned()))
                                    .and_then(|(_, view)| view.clone())
                            })
                            .flatten()
                    });
                let Some(view) = last.get(instrument).copied().or(held_view.as_ref()) else {
                    continue;
                };
                let family = self
                    .families
                    .get(instrument)
                    .filter(|fact| fact.at.decision_at_ns() <= now_ns)
                    .map(|fact| fact.family);
                let scale = draft.scenario.coordinates().entry().scale();
                let instrument_facts =
                    self.instrument_facts(view, instrument, scale, family, now_ns)?;
                let vi = (market == MarketId::Kr)
                    .then(|| self.quotes.vi_source(market, instrument, now_ns));
                let polled = self.polled_of(market, instrument, now_ns);
                self.gate_sources(
                    &mut sources,
                    market,
                    instrument,
                    (instrument_facts.quote, vi, polled),
                    now_ns,
                );
                // The score card's playbook (`after_breakout_now`, lead 6e F-8) reads the D1 lane.
                sources.set_bars(
                    market,
                    instrument,
                    Timeframe::D1,
                    readable_bars(&self.bars, instrument, Timeframe::D1, scale, now_ns),
                );
                // The score's inputs (FEAT-SCORE-READINGS, design §11 ①).
                let book_flow = super::score_sources::book_flow(
                    self.quotes.as_mut(),
                    market,
                    instrument,
                    now_ns,
                );
                self.score_sources(
                    &mut sources,
                    view,
                    instrument,
                    scale,
                    instrument_facts.quote,
                    book_flow,
                    now_ns,
                );
                facts
                    .instruments
                    .insert(instrument.to_owned(), instrument_facts);
            }
            lap(0, &mut spent_ns);
            // The account's starters, drafted before its one arbitration (they take sequence
            // values; lead 6e A7).
            let (starters, started) = self.starter_drafts(
                read,
                entries.triggered,
                &last,
                at,
                report,
                &mut facts,
                &mut sources,
                mid,
            )?;
            lap(1, &mut spent_ns);
            if mine.is_empty() && starters.is_empty() {
                continue;
            }
            // FLOW-1018 §1-4: the account's held lots contend for their sectors' roles — each
            // one's sector and RS read as an entry's (`plan` `tick_roles`). `facts` holds the
            // drafts' and starters' instruments alone: a held one is none of them.
            let held: Vec<String> = self
                .manage
                .lots()
                .filter(|lot| {
                    lot.account().account_id() == account && !lot.state().phase().is_terminal()
                })
                .map(|lot| lot.state().instrument_id().as_str().to_owned())
                .filter(|instrument| !facts.instruments.contains_key(instrument))
                .collect();
            for instrument in &held {
                self.rs_sources(&mut sources, market, instrument, now_ns);
                if let Some(sector) = self.sector_of(market, instrument, now_ns) {
                    facts.held_sectors.insert(instrument.clone(), sector);
                }
            }
            // The market's part every score supply reads (FEAT-SCORE-READINGS, design §11 ①).
            self.score_market_sources(&mut sources, market, now_ns);
            let candidates = match entries.triggered {
                Some(triggered) if !follows => triggered,
                _ => self.scan.candidates(),
            };
            // The setup pairs' open lots of this account — this tick's earlier
            // grants included (`open_entry` books them at once).
            let open = self.manage.open_lots_by_scope(&account);
            // The triggers the Shadow account holds for their broker truth or
            // quote (`hold_for_truth`); a paper account's batch holds none.
            let holds: BTreeMap<String, HeldTrigger> = self
                .truth_holds
                .iter()
                .map(|(candidate, hold)| {
                    (
                        candidate.clone(),
                        HeldTrigger {
                            since_ns: hold.since_ns,
                            state: hold.state,
                        },
                    )
                })
                .collect();
            let gates = GateInput {
                judgment: self.scan.judgment(),
                sources: &sources,
                holds: follows.then_some(&holds),
            };
            let marks = self.marked_holdings(&view, now_ns);
            // A live account's day of new risk as this tick's management adds left it: they
            // take it first (`plan::LiveCaps::daily_left`).
            let mut policy = read.policy.clone();
            if let Some(caps) = policy.live_caps.as_mut() {
                let scale = caps.daily_left.scale();
                let adds: i128 = gathered
                    .exits
                    .iter()
                    .chain(&gathered.entries)
                    .filter_map(|plan| {
                        let intent = plan.intents.first()?;
                        (intent.account().account_id() == account
                            && intent.side() == stock_position::Side::Buy)
                            .then(|| {
                                crate::execution::live_caps::notional(
                                    intent.limit().unwrap_or(plan.reservation_price),
                                    intent.qty(),
                                    scale,
                                )
                                .unwrap_or(i128::MAX)
                            })
                    })
                    .fold(0_i128, i128::saturating_add);
                let left = i128::from(caps.daily_left.raw())
                    .saturating_sub(adds)
                    .max(0);
                caps.daily_left = Money::new(i64::try_from(left).unwrap_or(i64::MAX), scale)
                    .map_err(|_| {
                        HostError::Contract("a live account's daily room is no money value")
                    })?;
            }
            // The room the account's link has left (`Rooms`).
            let room = *rooms.of(&account);
            lap(3, &mut spent_ns);
            // One capital order and one arbitration over the account's triggers and starters
            // (`plan::plan_together`, lead 6e A7).
            let planned =
                PlanAccount::from_view_marked(&view, &facts, &marks, now_ns).and_then(|planned| {
                    let mut seq = self.seq;
                    let setup = SetupCapital {
                        table: self.setup_priority.as_ref(),
                        open: &open,
                    };
                    // The account's standing capital rank (정민님 2026-10-21, `runner/rank.rs`).
                    let tick: BTreeSet<String> = mine
                        .iter()
                        .map(|draft| draft.candidate_id.as_str().to_owned())
                        .chain(
                            starters
                                .iter()
                                .map(|starter| starter.draft.candidate_id.as_str().to_owned()),
                        )
                        .collect();
                    let rank = self.rank_table(&rank::RankFor {
                        account: &account,
                        market,
                        planned: &planned,
                        policy: &policy,
                        mode: read.mode,
                        at,
                        open: &open,
                        tick: &tick,
                    });
                    plan_together(
                        &PlanInput {
                            drafts: &mine,
                            candidates,
                            active: &self.active,
                            account: &planned,
                            market: &facts,
                            policy: &policy,
                            mode: read.mode,
                            at,
                            frame_budget: room,
                            setup,
                            rank: Some(&rank),
                        },
                        &StarterInput {
                            starters: &starters,
                            candidates,
                            active: &self.active,
                            account: &planned,
                            market: &facts,
                            policy: &policy,
                            mode: read.mode,
                            at,
                            frame_budget: room,
                            started: &started,
                            setup,
                        },
                        &gates,
                        &mut seq,
                    )
                    .map(|batches| (batches, seq))
                });
            lap(2, &mut spent_ns);
            let (batch, starts) = match planned {
                Ok((batches, seq)) => {
                    self.seq = seq;
                    batches
                }
                Err(error) if !follows => {
                    let candidates = mine
                        .iter()
                        .map(|draft| &draft.candidate_id)
                        .chain(starters.iter().map(|starter| &starter.draft.candidate_id));
                    for candidate in candidates {
                        report.account_note(
                            &account,
                            candidate,
                            "PLAN_REFUSED",
                            format!("{}: {error}", error.code()),
                        );
                    }
                    continue;
                }
                Err(error) => {
                    report.refuse("plan", error.code(), &error);
                    for draft in &mine {
                        if let Err(refusal) =
                            self.scan
                                .release_trigger(&draft.candidate_id, error.code(), at)
                        {
                            report.refuse("scan.release_trigger", refusal.code(), &refusal);
                        }
                    }
                    continue;
                }
            };
            // FIX-1025 B6: the cards this account's triggers and starters were judged on, into the
            // day's records with the tick's own commit (`day_book.rs`).
            self.note_planned_cards(market, batch.cards.iter().chain(&starts.cards), now_ns);
            let left = rooms.of(&account);
            *left = left.saturating_sub(batch.plans.len() + starts.grants.len());
            // What the account's planner judged of the planning pass's drafts (FIX-1021 A3/A8).
            let refusals: Vec<(String, String)> = batch
                .no_trades
                .iter()
                .map(|row| {
                    (
                        row.candidate_id().as_str().to_owned(),
                        row.missing_condition()
                            .map(str::to_owned)
                            .or_else(|| {
                                row.capital_denial()
                                    .map(|denial| format!("CAPITAL_DENY:{}", denial.reason_code()))
                            })
                            .unwrap_or_default(),
                    )
                })
                .collect();
            self.mark_pass_judged(
                &account,
                market,
                &mine,
                &refusals,
                (read.view.cash_available.raw(), now_ns),
            );
            // The decisions' links, reported (no tape is stored): each draft's own — its trigger's
            // decision, which the batch's hang under — then the batch's and its starters'.
            let mut reported: BTreeSet<String> = report
                .plan_links
                .iter()
                .map(|link| link.link_id.clone())
                .collect();
            let drafts = mine
                .iter()
                .map(|draft| &draft.links)
                .chain(starters.iter().map(|starter| &starter.draft.links));
            for link in drafts.flatten().chain(&batch.links).chain(&starts.links) {
                if reported.insert(link.link_id.clone()) {
                    report.plan_links.push(link.clone());
                }
            }
            // One arbitration, one commit (on the triggers' batch when a trigger requested).
            gathered.allocations.extend(batch.allocation.clone());
            gathered.allocations.extend(starts.allocation.clone());
            // A defect of the gate refused these drafts and starters alone (`plan::gate`,
            // "Parity"): said loudly — each is its draft's row and release, its starter's skip,
            // too.
            for (candidate, code, condition) in batch.defects.iter().chain(&starts.defects) {
                report.refuse(
                    "plan.gate",
                    code,
                    format!("{account} {candidate}: {condition}"),
                );
            }
            if !follows {
                self.paper_entries(&account, market, &mine, batch, &last, at, gathered, report)?;
                self.apply_starters(read, starts, &last, at, gathered, report)?;
                continue;
            }
            judged_holds.extend(self.hold_for_truth(&batch, &mine, &last, at, report));
            report.skipped.extend(batch.skipped);
            gathered.no_trades.extend(batch.no_trades);
            let planned: BTreeSet<String> = batch
                .plans
                .iter()
                .filter_map(|plan| plan.intents.first())
                .map(|intent| intent.intent_id().as_str().to_owned())
                .collect();
            for directive in batch.directives {
                match directive {
                    CandidateDirective::MarkOrdered {
                        candidate,
                        intent_id,
                    } if !planned.contains(&intent_id) => {
                        if let Err(error) = self.scan.mark_ordered(&candidate, &intent_id, at) {
                            report.refuse("scan.mark_ordered", error.code(), &error);
                        }
                    }
                    CandidateDirective::MarkOrdered { .. } => {}
                    // 정민님 §19 ④ (2026-10-13): a card refused under the threshold, or with
                    // no score, stays on the watch list for its scenario's life — its row
                    // releases it under WATCH_BELOW_THRESHOLD (the why_not marker, the gate
                    // table's g19c1/g19c2; a weak story's accumulation pair, g19c3, under its own
                    // WATCH_STORY_WEAK), rescored at every later trigger, promoted when it
                    // clears (the planner's `watch_promoted_on_rescore`), dropped with its
                    // scenario (`watch:DROPPED`).
                    CandidateDirective::ReleaseTrigger {
                        candidate,
                        reason,
                        marker,
                    } => {
                        let code = marker.as_deref().unwrap_or(reason.code());
                        if let Err(error) = self.scan.release_trigger(&candidate, code, at) {
                            report.refuse("scan.release_trigger", error.code(), &error);
                        }
                    }
                }
            }
            let mut dropped = BTreeSet::new();
            for plan in batch.plans {
                let Some(intent_id) = plan
                    .intents
                    .first()
                    .map(|intent| intent.intent_id().as_str().to_owned())
                else {
                    continue;
                };
                // A held trigger's plan is named by the trigger's instant, not
                // the tick's (`plan::draft_decided_at`).
                let Some(draft) = mine.iter().find(|draft| {
                    draft_decided_at(draft).is_some_and(|decided| {
                        format!("{}{suffix}", entry_intent_id(&draft.candidate_id, decided))
                            == intent_id
                    })
                }) else {
                    report.refuse("plan", "PLAN_WITHOUT_DRAFT", &intent_id);
                    dropped.insert(intent_id);
                    continue;
                };
                if let Err(error) = self.scan.mark_ordered(&draft.candidate_id, &intent_id, at) {
                    report.refuse("scan.mark_ordered", error.code(), &error);
                    if let Err(refusal) =
                        self.scan
                            .release_trigger(&draft.candidate_id, error.code(), at)
                    {
                        report.refuse("scan.release_trigger", refusal.code(), &refusal);
                    }
                    dropped.insert(intent_id);
                    continue;
                }
                let atr = last
                    .get(draft.candidate_id.instrument_id())
                    .and_then(|view| entry_atr(view));
                let mut seq = self.seq;
                let opened = self.manage.open_entry(
                    &EntryOpening {
                        plan: &plan,
                        draft,
                        atr,
                        // A setup ladder's legs ride on its lot (`plan.rs` "Setup entries").
                        starter: batch.setup_ladders.get(&intent_id),
                        playbook: None,
                        take_profit: None,
                        ticket: None,
                        stop: batch.entry_stops.get(&intent_id).copied(),
                    },
                    self.composition.boot.calendar(market),
                    &mut seq,
                    at,
                );
                match opened {
                    Ok(opened) => {
                        self.seq = seq;
                        self.absorb(opened, at, gathered, report);
                        gathered.entries.push(plan);
                    }
                    Err(error) => {
                        report.refuse("manage.open_entry", error.code(), &error);
                        if let Err(refusal) =
                            self.scan
                                .release_order(&draft.candidate_id, error.code(), at)
                        {
                            report.refuse("scan.release_order", refusal.code(), &refusal);
                        }
                        dropped.insert(intent_id);
                    }
                }
            }
            self.apply_starters(read, starts, &last, at, gathered, report)?;
        }
        lap(3, &mut spent_ns);
        self.end_unjudged_holds(&judged_holds, at, report);
        for (name, ns) in [
            ("tick.plan.entries.facts", spent_ns[0]),
            ("tick.plan.entries.starters", spent_ns[1]),
            ("tick.plan.entries.together", spent_ns[2]),
            ("tick.plan.entries.rest", spent_ns[3]),
        ] {
            report
                .stage_ns
                .push((name, u64::try_from(ns).unwrap_or(u64::MAX)));
        }
        Ok(())
    }

    /// Whether the gate preview is due at `now_ns`
    /// ([`Runner::set_gate_preview`]): on, and never run yet, run at least its
    /// interval ago, or run at a later instant (a clock that went back).
    fn gate_preview_due(&self, now_ns: i64) -> bool {
        self.gate_preview.as_ref().is_some_and(|state| {
            state
                .at_ns
                .is_none_or(|last| now_ns < last || now_ns - last >= state.every_ns)
        })
    }

    /// The gate preview (`gate_preview.rs`): every candidate waiting for its
    /// entry, for the Shadow account of its market — at most
    /// [`PREVIEW_MAX_PER_RUN`] judged by the planner's own gates 0–5 (the
    /// never judged first, then the longest unjudged), the others' last
    /// verdict carried. Nothing written, no sequence value taken, no candidate
    /// moved. `views` = the tick's (an instrument's last one is its facts'
    /// view); `accounts` as [`preview_accounts`] took them.
    fn preview_gates(
        &mut self,
        views: &[TruthView],
        accounts: &[PreviewAccount],
        at: Pit4,
    ) -> Vec<GatePreview> {
        let Some(mut state) = self.gate_preview.take() else {
            return Vec::new();
        };
        let started = std::time::Instant::now();
        let now_ns = at.decision_at_ns();
        let waiting: Vec<(&CandidateId, Option<&PreviewSource>)> = self
            .scan
            .candidates()
            .iter()
            .filter(|record| waits_for_entry(record))
            .map(|record| (record.id(), self.scan.preview_source(record.id())))
            .collect();
        // Every (account, candidate) the preview owes a verdict, in account
        // then candidate order.
        let mut owed: Vec<(usize, &CandidateId, Option<&PreviewSource>)> = Vec::new();
        for (index, account) in accounts.iter().enumerate() {
            for (candidate, source) in &waiting {
                if self.markets.get(candidate.instrument_id()) == Some(&account.market) {
                    owed.push((index, candidate, *source));
                }
            }
        }
        let key = |index: usize, candidate: &CandidateId| {
            (
                accounts[index].account.clone(),
                candidate.as_str().to_owned(),
            )
        };
        // The never judged first, then the longest unjudged (each pair's key read once, not at
        // every comparison).
        let judged_at: Vec<Option<i64>> = owed
            .iter()
            .map(|(index, candidate, _)| {
                state
                    .last
                    .get(&key(*index, candidate))
                    .map(|held| held.at_ns)
            })
            .collect();
        let mut order: Vec<usize> = (0..owed.len()).collect();
        order.sort_by_key(|&i| (judged_at[i], i));
        order.truncate(PREVIEW_MAX_PER_RUN);
        let mut run = PreviewRun {
            at,
            views: last_views(views),
            quotes: &mut *state.quotes,
            accounts: accounts
                .iter()
                .map(|account| {
                    // The real planner names a held instrument's sector from
                    // the drafts' facts only: one planner account for every
                    // candidate on an instrument the account does not hold.
                    let base = account.view.clone().and_then(|view| {
                        PlanAccount::from_view_marked(
                            &view,
                            &PlanMarket::default(),
                            &self.marked_holdings(&view, now_ns),
                            now_ns,
                        )
                        .map_err(|error| format!("{}: {error}", error.code()))
                    });
                    (
                        account,
                        base,
                        self.manage.open_lots_by_scope(&account.account),
                    )
                })
                .collect(),
            readiness: BTreeMap::new(),
        };
        // OVERHAUL-1103 item 3: judged in that order inside the run's wall-time budget — after
        // the first PREVIEW_MIN_PER_RUN, no further pair once PREVIEW_BUDGET has passed; the rest
        // keep their last verdict (or wait QUEUED) and lead the next run. A run's time is bounded
        // whatever the waiting set or the instruments' views cost.
        let mut fresh: BTreeMap<usize, PreviewOutcome> = BTreeMap::new();
        for (n, &i) in order.iter().enumerate() {
            if n >= PREVIEW_MIN_PER_RUN && started.elapsed() >= PREVIEW_BUDGET {
                break;
            }
            let (index, candidate, source) = owed[i];
            fresh.insert(i, self.preview_one(&mut run, index, candidate, source));
        }
        drop(run);
        let mut out = Vec::with_capacity(owed.len());
        let mut kept = BTreeMap::new();
        for (i, (index, candidate, source)) in owed.iter().enumerate() {
            let account = &accounts[*index];
            let held = state.last.get(&key(*index, candidate));
            let judged = fresh.remove(&i);
            // A pair neither judged now nor judged before waits QUEUED and is not kept: it stays
            // "never judged", first in the next run's order.
            let keep = judged.is_some() || held.is_some();
            let preview = match (judged, held) {
                (None, Some(held)) => held.clone(),
                (judged, _) => GatePreview {
                    candidate_id: (*candidate).clone(),
                    account_id: account.account.clone(),
                    instrument: candidate.instrument_id().to_owned(),
                    market: account.market,
                    at_ns: now_ns,
                    source_decided_at_ns: source.map(|source| source.decided_at_ns),
                    outcome: judged.unwrap_or_else(|| PreviewOutcome::NotPreviewed {
                        code: "QUEUED",
                        why: format!(
                            "a later preview judges it: at most {PREVIEW_MAX_PER_RUN} a run \
                             within {} ms, the never judged first",
                            PREVIEW_BUDGET.as_millis()
                        ),
                    }),
                },
            };
            if keep {
                kept.insert(key(*index, candidate), preview.clone());
            }
            out.push(preview);
        }
        // Candidates that wait no more leave the carried verdicts.
        state.last = kept;
        state.at_ns = Some(now_ns);
        self.gate_preview = Some(state);
        out
    }

    /// One waiting candidate's verdict for `run`'s account `account`
    /// ([`Runner::preview_gates`]): the draft its trigger would make now — its
    /// latest waiting decision decided at the tick's instant, keyed from a
    /// copy of the cursor — through [`judge_one`] as the tick's only trigger;
    /// first what would keep the scan from stepping it at all (`scan.rs` step
    /// 6: a package not stepping, a required capability not available).
    fn preview_one(
        &self,
        run: &mut PreviewRun<'_>,
        account: usize,
        candidate: &CandidateId,
        source: Option<&PreviewSource>,
    ) -> PreviewOutcome {
        let not = |code: &'static str, why: String| PreviewOutcome::NotPreviewed { code, why };
        let at = run.at;
        let now_ns = at.decision_at_ns();
        let instrument = candidate.instrument_id();
        let (preview_account, base, open) = &run.accounts[account];
        let Some(source) = source else {
            return not(
                "NO_WAITING_DECISION",
                "no decision of this process waited for the candidate yet (a restart \
                 keeps none until its next one)"
                    .to_string(),
            );
        };
        let view = match &preview_account.view {
            Ok(view) => view,
            Err(why) => return not("ACCOUNT_UNREADABLE", why.clone()),
        };
        let Some((record, scenario)) = self
            .scan
            .candidates()
            .get(candidate)
            .and_then(|record| record.scenario().map(|scenario| (record, scenario)))
        else {
            return not(
                "DRAFT_REFUSED",
                "the candidate holds no scenario to draft on".to_string(),
            );
        };
        let Some(member) = self.active.members.get(candidate.strategy_id()) else {
            return not(
                "PACKAGE_NOT_ACTIVE",
                format!("{} is not in the active set", candidate.strategy_id()),
            );
        };
        let loaded = &member.verified.compiled.frozen.ir.identity.version;
        if loaded != candidate.strategy_version() {
            return not(
                "PACKAGE_NOT_ACTIVE",
                format!(
                    "{}@{loaded} is loaded, the candidate is {}@{}",
                    candidate.strategy_id(),
                    candidate.strategy_id(),
                    candidate.strategy_version()
                ),
            );
        }
        // The tick's view of the instrument, else common truth's at the
        // tick's instant — as the boot's views read it.
        let owned;
        let truth = match run.views.get(instrument) {
            Some(view) => *view,
            None => match self
                .composition
                .view(preview_account.market, instrument, 0, now_ns)
            {
                Ok(view) => {
                    owned = view;
                    &owned
                }
                Err(error) => return not("NO_VIEW", error.to_string()),
            },
        };
        let readiness = run
            .readiness
            .entry(instrument.to_owned())
            .or_insert_with(|| self.scan.readiness(truth, &self.bars, at));
        match readiness
            .iter()
            .find(|package| package.strategy_id == candidate.strategy_id())
        {
            None => {
                return not(
                    "PACKAGE_NOT_STEPPING",
                    format!("the scan loads no {}", candidate.strategy_id()),
                );
            }
            Some(package) if !package.steps => {
                return not(
                    "PACKAGE_NOT_STEPPING",
                    package
                        .not_ready
                        .clone()
                        .unwrap_or_else(|| "the package is not ACTIVE".to_string()),
                );
            }
            Some(package) if !package.blocked.is_empty() => {
                return not(
                    "SCAN_DATA_NOT_READY",
                    format!(
                        "DATA_NOT_READY: required capabilities not available: {}",
                        package.blocked.join(", ")
                    ),
                );
            }
            Some(_) => {}
        }
        if source.fact_ids.is_empty() {
            return not(
                "NO_MARKET_FACT",
                "the candidate's last waiting decision read no market fact (a trigger reads \
                 its bar)"
                    .to_string(),
            );
        }
        let scale = scenario.coordinates().entry().scale();
        let quote = match run.quotes.quote(preview_account.market, instrument, now_ns) {
            Ok(quote) => quote,
            Err(error) => return not("FACTS_UNREADABLE", error.to_string()),
        };
        let broker_band = run
            .quotes
            .broker_limits(preview_account.market, instrument, now_ns);
        let family = self
            .families
            .get(instrument)
            .filter(|fact| fact.at.decision_at_ns() <= now_ns)
            .map(|fact| fact.family);
        let mut facts = self.facts_with(truth, instrument, scale, family, now_ns, quote);
        facts.broker_band = broker_band;
        // The gate table's inputs of the instrument, read as its facts were.
        let market = preview_account.market;
        let mut sources = Sources::default();
        self.account_sources(
            &mut sources,
            market,
            view,
            (preview_account.policy.quote_max_age_ns, None),
            now_ns,
        );
        let vi_source =
            (market == MarketId::Kr).then(|| run.quotes.vi_source(market, instrument, now_ns));
        self.gate_sources(
            &mut sources,
            market,
            instrument,
            (quote, vi_source, self.polled_of(market, instrument, now_ns)),
            now_ns,
        );
        // The score card's playbook (`after_breakout_now`, lead 6e F-8) reads the D1 lane.
        sources.set_bars(
            market,
            instrument,
            Timeframe::D1,
            readable_bars(&self.bars, instrument, Timeframe::D1, scale, now_ns),
        );
        // The score's inputs (FEAT-SCORE-READINGS, design §11 ①), read as its facts were.
        let book_flow =
            super::score_sources::book_flow(&mut *run.quotes, market, instrument, now_ns);
        self.score_sources(
            &mut sources,
            truth,
            instrument,
            scale,
            quote,
            book_flow,
            now_ns,
        );
        self.score_market_sources(&mut sources, market, now_ns);
        let drafted = draft_for(
            record,
            scenario,
            &DraftSource {
                decided_at_ns: now_ns,
                ..source.draft_source(&member.verified.compiled.abi)
            },
            self.seq,
        );
        let (draft, keyed_to) = match drafted {
            Ok(drafted) => drafted,
            Err(PlanFailure::Package(why)) => return not("DRAFT_REFUSED", why),
            Err(PlanFailure::Fatal(error)) => {
                return not("DRAFT_REFUSED", format!("{}: {error}", error.code()));
            }
        };
        let market = PlanMarket {
            instruments: BTreeMap::from([(instrument.to_owned(), facts)]),
            held_sectors: BTreeMap::new(),
            // G2 safety audit 2 LOW 10: the instrument's rebuy watch in force on the preview's
            // account, as the tick's planner reads it (`g12r`) — the preview says the hold too.
            rebuy: self
                .manage
                .rebuy_gates(&preview_account.account, &self.bars, now_ns)
                .into_iter()
                .filter(|(held, _)| held == instrument)
                .collect(),
            // 2026-10-28: the instrument's re-entry cooldown on the preview's account (`g12k`).
            cooldown: self
                .manage
                .cooldown_gates(
                    &preview_account.account,
                    self.composition.boot.calendar(market),
                    now_ns,
                )
                .into_iter()
                .filter(|(held, _)| held == instrument)
                .collect(),
            // The instrument's own: the junk filter now (`g12j`), as the tick reads it.
            junk: self.junk_holds(market, std::iter::once(instrument), now_ns),
        };
        let held;
        let planned = if view.deployed_by_instrument.contains_key(instrument) {
            match PlanAccount::from_view_marked(
                view,
                &market,
                &self.marked_holdings(view, now_ns),
                now_ns,
            ) {
                Ok(planned) => {
                    held = planned;
                    &held
                }
                Err(error) => {
                    return not("ACCOUNT_UNREADABLE", format!("{}: {error}", error.code()));
                }
            }
        } else {
            match base {
                Ok(planned) => planned,
                Err(why) => return not("ACCOUNT_UNREADABLE", why.clone()),
            }
        };
        let input = PlanInput {
            drafts: &[],
            candidates: self.scan.candidates(),
            active: &self.active,
            account: planned,
            market: &market,
            policy: &preview_account.policy,
            mode: preview_account.mode,
            at,
            // Gate 6 — the outbox's room — is outside `judge_one`.
            frame_budget: 0,
            setup: SetupCapital {
                table: self.setup_priority.as_ref(),
                open,
            },
            // A preview judges one draft alone: no standing rank.
            rank: None,
        };
        let gates = GateInput {
            judgment: self.scan.judgment(),
            sources: &sources,
            holds: None,
        };
        match judge_one(&draft, &input, &gates, &BTreeMap::new(), keyed_to) {
            Ok(Ok(sized)) => PreviewOutcome::passes(&sized),
            Ok(Err(refusal)) => PreviewOutcome::refused(&refusal),
            Err(error) => not("PLAN_REFUSED", format!("{}: {error}", error.code())),
        }
    }

    /// A paper account's planner batch into the tick: each granted plan opens
    /// the account's own lot (its id suffixed, `plan::account_suffix`) with no
    /// candidate move, the drafts it hangs under go on the account's tape, and
    /// what it refused or left alone is reported, not committed.
    #[allow(clippy::too_many_arguments)]
    fn paper_entries(
        &mut self,
        account: &str,
        market: MarketId,
        mine: &[EntryIntentDraft],
        batch: PlanBatch,
        last: &BTreeMap<&str, &TruthView>,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<()> {
        // A paper account's `PAPER`, a live one's `LIMITED_LIVE`: the same `#<account_id>`.
        let mode = self
            .account(account)
            .map(|held| held.mode)
            .ok_or(HostError::Contract(
                "a broker account's batch without its account",
            ))?;
        let suffix = account_suffix(account, mode);
        for skipped in batch.skipped {
            report.account_note(
                account,
                &skipped.candidate,
                "SKIPPED",
                format!("{}: {}", skipped.code, skipped.detail),
            );
        }
        let now_ns = at.decision_at_ns();
        for draft in mine {
            // Judged now: a lapse is kept below, anything else ends the retry.
            let key = (account.to_owned(), draft.candidate_id.as_str().to_owned());
            if !batch
                .no_trades
                .iter()
                .any(|row| row.candidate_id() == &draft.candidate_id && truth_lapsed(row))
            {
                self.paper_truth_lapsed.remove(&key);
            }
        }
        for row in batch.no_trades {
            let reasons: Vec<&str> = row.reasons().iter().map(|reason| reason.code()).collect();
            let mut detail = reasons.join(",");
            if let Some(condition) = row.missing_condition() {
                detail = format!("{detail}: {condition}");
            }
            if truth_lapsed(&row) {
                let view = last
                    .get(row.candidate_id().instrument_id())
                    .map(|view| (*view).clone());
                let held = self
                    .paper_truth_lapsed
                    .entry((account.to_owned(), row.candidate_id().as_str().to_owned()))
                    .or_insert((now_ns, None));
                if let Some(view) = view {
                    held.1 = Some(view);
                }
                let since = held.0;
                if now_ns.saturating_sub(since) < TRUTH_HOLD_NS {
                    report.account_note(account, row.candidate_id(), "HELD_FOR_TRUTH", detail);
                    continue;
                }
            }
            report.account_note(account, row.candidate_id(), "NO_TRADE", detail);
        }
        self.paper_truth_lapsed
            .retain(|_, (since, _)| now_ns.saturating_sub(*since) < TRUTH_HOLD_NS);
        let mut dropped = BTreeSet::new();
        for plan in batch.plans {
            let Some(intent_id) = plan
                .intents
                .first()
                .map(|intent| intent.intent_id().as_str().to_owned())
            else {
                continue;
            };
            let Some(draft) = mine.iter().find(|draft| {
                draft_decided_at(draft).is_some_and(|decided| {
                    let named = entry_intent_id(&draft.candidate_id, decided);
                    format!("{named}{suffix}") == intent_id
                })
            }) else {
                report.refuse("plan", "PLAN_WITHOUT_DRAFT", &intent_id);
                dropped.insert(intent_id);
                continue;
            };
            let atr = last
                .get(draft.candidate_id.instrument_id())
                .and_then(|view| entry_atr(view));
            let mut seq = self.seq;
            let opened = self.manage.open_entry(
                &EntryOpening {
                    plan: &plan,
                    draft,
                    atr,
                    // A setup ladder's legs ride on its lot (`plan.rs` "Setup entries").
                    starter: batch.setup_ladders.get(&intent_id),
                    playbook: None,
                    take_profit: None,
                    ticket: None,
                    stop: batch.entry_stops.get(&intent_id).copied(),
                },
                self.composition.boot.calendar(market),
                &mut seq,
                at,
            );
            match opened {
                Ok(opened) => {
                    self.seq = seq;
                    self.absorb(opened, at, gathered, report);
                    gathered.entries.push(plan);
                }
                Err(error) => {
                    report.account_note(
                        account,
                        &draft.candidate_id,
                        "LOT_REFUSED",
                        format!("{}: {error}", error.code()),
                    );
                    dropped.insert(intent_id);
                }
            }
        }
        Ok(())
    }

    /// Step ⑥½ (`STRATEGY.md` §5-2): each candidate the scan closed this tick
    /// writes off its open starter lot's plan — and leaves the lot when its
    /// scenario was invalidated — and each trigger of a candidate with an open
    /// starter lot whose main entry is planned becomes that main entry
    /// (`ManageRuntime::on_main_trigger_of`) instead of a new lot — account by
    /// account: each account's own starter lot. A trigger the Shadow
    /// account's management neither ordered nor released is released here; a
    /// paper account's answer moves no candidate. Returns the `(account,
    /// candidate)` pairs whose trigger was such a main entry: not that
    /// account's draft.
    fn starter_lots(
        &mut self,
        host: &HostService,
        reads: &[AccountRead],
        drafts: &[EntryIntentDraft],
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<BTreeSet<(String, String)>> {
        let now_ns = at.decision_at_ns();
        let mut handled = BTreeSet::new();
        let closes: Vec<ClosedCandidate> = report
            .candidates_closed
            .iter()
            .filter(|closed| {
                self.manage.lots().any(|lot| {
                    lot.memory().is_starter()
                        && lot.memory().candidate_id() == &closed.candidate_id
                        && !lot.state().phase().is_terminal()
                })
            })
            .cloned()
            .collect();
        // Each account's own starter lot of a triggered candidate; a lot of
        // an account that is not of the draft's market cannot exist.
        let mut mains: Vec<(String, bool, EntryIntentDraft)> = Vec::new();
        for draft in drafts {
            for read in reads {
                let account = read.key.account_id();
                if self
                    .manage
                    .starter_lot_of(&draft.candidate_id, account)
                    .is_some()
                {
                    mains.push((account.to_owned(), read.primary, draft.clone()));
                }
            }
        }
        if closes.is_empty() && mains.is_empty() {
            return Ok(handled);
        }
        let gates = self.gates(host, reads, now_ns)?;
        for closed in closes {
            let Some(account) = self.account_of_candidate(&closed.candidate_id) else {
                continue;
            };
            let Some(market) = self
                .markets
                .get(closed.candidate_id.instrument_id())
                .copied()
            else {
                continue;
            };
            let calendar = self.composition.boot.calendar(market);
            let session = calendar.session_state(now_ns).ok();
            let evidence: Vec<EventId> = closed
                .evidence_refs
                .iter()
                .filter_map(|reference| EventId::new(reference.clone()).ok())
                .collect();
            let mut seq = self.seq;
            let result = self.manage.on_candidate_closed(
                &closed.candidate_id,
                closed.why == CandidateTerminalReason::ThesisInvalidated,
                &evidence,
                session,
                calendar,
                &gates,
                &mut seq,
                at,
            );
            self.manage_result(
                "manage.on_candidate_closed",
                result,
                seq,
                &account,
                at,
                gathered,
                report,
            );
        }
        for (account, shadow, draft) in &mains {
            let Some(market) = self
                .markets
                .get(draft.candidate_id.instrument_id())
                .copied()
            else {
                continue;
            };
            handled.insert((account.clone(), draft.candidate_id.as_str().to_owned()));
            let calendar = self.composition.boot.calendar(market);
            let session = calendar.session_state(now_ns).ok();
            let mut seq = self.seq;
            let answered = match self
                .manage
                .on_main_trigger_of(draft, account, session, calendar, &gates, &mut seq, at)
            {
                Ok(Some(batch)) => {
                    let answered = batch.outputs.iter().any(|output| {
                        matches!(
                            output,
                            ManageOutput::Candidate(
                                CandidateMove::Ordered { candidate, .. }
                                    | CandidateMove::TriggerReleased { candidate, .. }
                            ) if candidate == &draft.candidate_id
                        )
                    });
                    self.seq = seq;
                    self.absorb(batch, at, gathered, report);
                    answered
                }
                Ok(None) => false,
                Err(error) if !*shadow => {
                    report.account_note(
                        account,
                        &draft.candidate_id,
                        "MAIN_REFUSED",
                        format!("{}: {error}", error.code()),
                    );
                    true
                }
                Err(error) => {
                    report.refuse("manage.on_main_trigger", error.code(), &error);
                    false
                }
            };
            if *shadow
                && !answered
                && let Err(error) = self
                    .scan
                    .release_trigger(&draft.candidate_id, MAIN_REFUSED, at)
            {
                report.refuse("scan.release_trigger", error.code(), &error);
            }
        }
        Ok(handled)
    }

    /// The §3-3 grade of an S04 candidate at `now_ns` (`derive_grade.rs`,
    /// `stock_strategy::candidate_grade`), its trigger the scenario's entry
    /// and `hidden_gem` the instrument's decided §3-2 grade. `None` for any
    /// other package, an instrument whose market no view has said, or one
    /// without a knowable completed daily bar. The RS cross-section's universe
    /// is the instruments the views attributed to the market, benchmarks left
    /// out.
    fn candidate_grade(
        &mut self,
        candidate: &CandidateId,
        scenario: &ScenarioEnvelope,
        hidden_gem: Option<stock_strategy::accumulate::Grade>,
        now_ns: i64,
    ) -> Option<CandidateGradeReport> {
        if candidate.strategy_id() != S04_STRATEGY_ID {
            return None;
        }
        self.candidate_report(candidate, scenario, hidden_gem, now_ns)
    }

    /// [`Runner::candidate_grade`]'s report for a candidate of any package — what the SCENARIO
    /// document records (R1): `None` for an instrument whose market no view has said, or one
    /// without a knowable completed daily bar.
    fn candidate_report(
        &mut self,
        candidate: &CandidateId,
        scenario: &ScenarioEnvelope,
        hidden_gem: Option<stock_strategy::accumulate::Grade>,
        now_ns: i64,
    ) -> Option<CandidateGradeReport> {
        let instrument = candidate.instrument_id();
        let market = *self.markets.get(instrument)?;
        let screen = self.screen_of(instrument, market, now_ns)?;
        let trigger = stock_data::bar::to_f64(scenario.coordinates().entry());
        Some(grade_candidate(&screen, Some(trigger), hidden_gem))
    }

    /// The daily screen of `instrument` in `market` at `now_ns`
    /// (`derive_grade.rs`): the cross-section's universe is the instruments the
    /// views attributed to the market, benchmarks left out; with the DAT-24
    /// input tags the screeners gate on (`ScreenFacts::inputs`). `None`
    /// without a knowable completed daily bar.
    fn screen_of(
        &mut self,
        instrument: &str,
        market: MarketId,
        now_ns: i64,
    ) -> Option<stock_strategy::candidate_grade::ScreenFacts> {
        let markets = &self.markets;
        let derivation = self.derivation.as_ref();
        let universe = || -> Vec<&str> {
            markets
                .iter()
                .filter(|(id, of)| {
                    **of == market && !derivation.is_some_and(|d| d.is_benchmark(id))
                })
                .map(|(id, _)| id.as_str())
                .collect()
        };
        let benchmark = derivation.and_then(|d| d.benchmark_of(market));
        let mut screen = self
            .grades
            .screen(&self.bars, instrument, market, &universe, benchmark, now_ns)?;
        // `plan/DAT.md` DAT-24: the screeners' input tags as knowable at the
        // instant, made on or after the screen's as-of session
        // (`runner_inputs.rs`) — undecided with why otherwise.
        let as_of = local_datetime(screen.as_of_bar_ns, market_tz(market)).date_naive();
        screen.inputs = self
            .lake_inputs
            .screen_inputs(market, instrument, now_ns, as_of);
        Some(screen)
    }

    /// The starters of one account (`plan::plan_starters`) over the candidates
    /// that wait for their trigger in a package that plans a starter, each on
    /// its instrument's last view of the tick; every granted starter opens its
    /// lot with its plan (`Runner::starter_drafts`, `Runner::apply_starters`).
    ///
    /// Only a candidate inside its band becomes a draft
    /// ([`decide_starter_band`] at `plan::starter_band_bp`, pre-judged here so a
    /// waiting candidate writes nothing; the planner checks the same band):
    /// confirmed by a socket print, its price below the trigger within the
    /// draft's own chase cap (정민님 2026-10-13 decision h: one definition — the
    /// score card the planner sizes by, and this band — and one confirmation).
    /// The grade and the source ride the draft to be recorded on the
    /// `CAPITAL_DECISION` (`plan::starter_record`), never gates. They are
    /// [`Runner::candidate_grade`]'s (`derive_grade.rs`,
    /// `stock_strategy::candidate_grade`): the §3-3 grade over the axes this
    /// runner can measure — A only when the measured hits reach the A cut, a
    /// B or C that the unmeasured axes could still lift to A reads as unknown
    /// — and the source when the decided `HIDDEN_GEM.GRADE` is A (§3-1, the
    /// four-condition intersection) or `SEPA_STAGE2` / `MEGA_MULTIDAY` /
    /// `SWING_QUALITY` matched. A granted starter's read set carries the
    /// daily bar the grade is as of (and the §3-2 grade when it is the
    /// source).
    /// The tick's starters of `read`'s account (`StarterDraft`s, module doc above), drafted —
    /// each takes sequence values — before the account's one arbitration
    /// (`plan::plan_together`, A7): their facts and the gate table's inputs join the triggers'
    /// (`facts`, `sources`); the candidates that have had their starter come back with them.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn starter_drafts(
        &mut self,
        read: &AccountRead,
        triggered: Option<&CandidateRegistry>,
        last: &BTreeMap<&str, &TruthView>,
        at: Pit4,
        report: &mut TickReport,
        facts: &mut PlanMarket,
        sources: &mut Sources,
        mid: &mut dyn FnMut() -> Result<()>,
    ) -> Result<(Vec<StarterDraft>, BTreeSet<String>)> {
        let key = &read.key;
        let shadow = read.is_shadow();
        let follows = read.primary;
        let account = key.account_id().to_owned();
        let market = key.market();
        let now_ns = at.decision_at_ns();
        // One starter per scenario and account.
        let started = self.manage.started_candidates_of(&account);
        let prints = CapabilityId(PRINTS.to_owned());
        let mut starters = Vec::new();
        // A paper account waits on the candidates as the scan left them, and
        // starts only what its tradable list holds.
        let registry = match triggered {
            Some(triggered) if !follows => triggered,
            _ => self.scan.candidates(),
        };
        let records: Vec<(CandidateId, ScenarioEnvelope)> = registry
            .iter()
            .filter(|record| {
                record.is_open()
                    && matches!(record.entry(), Some(EntryState::Watch | EntryState::Armed))
                    && !started.contains(record.id().as_str())
                    && self.markets.get(record.id().instrument_id()) == Some(&market)
                    && (shadow || self.tradable(&account, record.id().instrument_id()))
                    && self
                        .active
                        .members
                        .get(record.id().strategy_id())
                        .is_some_and(|member| {
                            let ir = &member.verified.compiled.frozen.ir;
                            // A setup package's pair takes a starter on T2
                            // only (`plan.rs` "Setup entries").
                            plans_starter(&ir.capital_policy) && takes_starter(ir, record.id())
                        })
                    // A support scenario rests at its line (TRADING-PIPELINE §7-3): no starter.
                    && record
                        .scenario()
                        .is_none_or(|scenario| scenario.coordinates().support().is_none())
            })
            .filter_map(|record| Some((record.id().clone(), record.scenario()?.clone())))
            .collect();
        for (candidate, scenario) in records {
            mid()?;
            let instrument = candidate.instrument_id();
            let Some(view) = last.get(instrument) else {
                continue;
            };
            let Some(print) = view.facts.get(&prints) else {
                continue;
            };
            let Some(close) = print.values.get("close") else {
                continue;
            };
            let Ok(price) = Price::new(close.raw(), close.scale()) else {
                continue;
            };
            let family = self
                .families
                .get(instrument)
                .filter(|fact| fact.at.decision_at_ns() <= now_ns)
                .map(|fact| fact.family);
            // Decision h: the band the planner checks too (`plan::starter_band_bp`) — the grade
            // and the source are recorded, never gates.
            let band_bp = self
                .active
                .members
                .get(candidate.strategy_id())
                .map_or(0, |member| {
                    super::plan::starter_band_bp(
                        &member.verified.compiled.frozen.ir,
                        &candidate,
                        family,
                    )
                });
            let eligible = decide_starter_band(
                i128::from(price.raw()),
                i128::from(scenario.coordinates().entry().raw()),
                ApproachSide::Below,
                band_bp,
            );
            if !eligible.eligible {
                continue;
            }
            // The grade and the source are recorded, never gates (decision h): read only for a
            // candidate inside its band — 2026-10-20 every waiting candidate was graded every tick
            // before this check, ~200 screens a tick (`tick.plan.entries.starters` 3.5 s).
            // The §3-3 grade and the §5-2 source axis (doc above).
            let hidden_gem = decided_grade(view);
            let graded = self.candidate_grade(&candidate, &scenario, hidden_gem, now_ns);
            let grade = graded
                .as_ref()
                .and_then(CandidateGradeReport::starter_grade);
            let source_eligible = graded
                .as_ref()
                .and_then(|r| r.source_eligible)
                .or((hidden_gem == Some(stock_strategy::accumulate::Grade::A)).then_some(true));
            let Ok(print_id) = fact_event_id(print) else {
                continue;
            };
            let mut read = vec![print_id];
            // The grade's evidence on the decision tape: the daily bar the
            // screen is as of, and the §3-2 grade when it is the source.
            if let Some(graded) = &graded {
                let mut evidence = vec![CapabilityId("OHLCV.D1".to_owned())];
                if graded.source_tags.iter().any(|tag| tag == "HIDDEN_GEM") {
                    evidence.push(CapabilityId(
                        super::derive_acc::HIDDEN_GEM_GRADE.to_string(),
                    ));
                }
                for capability in &evidence {
                    if let Some(fact) = view.facts.get(capability)
                        && let Ok(id) = fact_event_id(fact)
                        && !read.contains(&id)
                    {
                        read.push(id);
                    }
                }
            }
            let atr = entry_atr(view).and_then(|atr| {
                if atr.scale() <= price.scale() {
                    atr.normalize_to(price.scale()).ok()
                } else {
                    let factor = 10_i64.checked_pow(u32::from(atr.scale() - price.scale()))?;
                    atr.round_to_tick(factor, RoundMode::Up)
                        .ok()?
                        .normalize_to(price.scale())
                        .ok()
                }
            });
            if let Some(atr_fact) = view.facts.get(&CapabilityId(ATR_FEATURE.to_owned()))
                && let Ok(id) = fact_event_id(atr_fact)
            {
                read.push(id);
            }
            // The ladder's supports, and why there are none when there are
            // none (`plan.rs` "starters": stamped with the plan's shape).
            let (supports, supports_absent) = match self
                .derivation
                .as_ref()
                .and_then(|derivation| derivation.key_levels(instrument))
            {
                None => (Vec::new(), Some(SUPPORTS_NO_KEY_LEVELS)),
                Some((_, levels)) => match build_structures_below(levels, Some(price), None) {
                    Err(_) => (Vec::new(), Some(SUPPORTS_UNREADABLE)),
                    Ok(levels) if levels.is_empty() => (Vec::new(), Some(SUPPORTS_NONE_BELOW)),
                    Ok(levels) => (
                        levels
                            .into_iter()
                            .map(|level| i128::from(level.raw()))
                            .collect(),
                        None,
                    ),
                },
            };
            let mut seq = self.seq;
            let draft = match starter_draft(
                &candidate,
                &scenario,
                &self.active,
                read,
                view.delivery_seq,
                at,
                &mut seq,
            ) {
                Ok(draft) => draft,
                Err(error) => {
                    report.refuse("plan.starter_draft", error.code(), &error);
                    continue;
                }
            };
            self.seq = seq;
            let scale = scenario.coordinates().entry().scale();
            let instrument_facts =
                self.instrument_facts(view, instrument, scale, family, now_ns)?;
            let vi =
                (market == MarketId::Kr).then(|| self.quotes.vi_source(market, instrument, now_ns));
            let polled = self.polled_of(market, instrument, now_ns);
            self.gate_sources(
                sources,
                market,
                instrument,
                (instrument_facts.quote, vi, polled),
                now_ns,
            );
            // The score card's playbook (`after_breakout_now`, lead 6e F-8) reads the D1 lane.
            sources.set_bars(
                market,
                instrument,
                Timeframe::D1,
                readable_bars(&self.bars, instrument, Timeframe::D1, scale, now_ns),
            );
            // The score's inputs (FEAT-SCORE-READINGS, design §11 ①).
            let book_flow =
                super::score_sources::book_flow(self.quotes.as_mut(), market, instrument, now_ns);
            self.score_sources(
                sources,
                view,
                instrument,
                scale,
                instrument_facts.quote,
                book_flow,
                now_ns,
            );
            facts
                .instruments
                .insert(instrument.to_owned(), instrument_facts);
            starters.push(StarterDraft {
                draft,
                price,
                price_quality: print.quality,
                price_at_ns: print.occurred_at_ns,
                supports_below: supports,
                supports_absent,
                atr: atr.map(|atr| i128::from(atr.raw())),
                grade,
                source_eligible,
            });
        }
        Ok((starters, started))
    }

    /// The account's starters as its one arbitration left them (`plan::plan_together`): the
    /// skipped reported, each grant's lot opened with its plan, the granted ones' links on the
    /// tape.
    fn apply_starters(
        &mut self,
        read: &AccountRead,
        batch: StarterBatch,
        last: &BTreeMap<&str, &TruthView>,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<()> {
        let shadow = read.primary;
        let account = read.key.account_id().to_owned();
        let market = read.key.market();
        if shadow {
            report.skipped.extend(batch.skipped);
        } else {
            for skipped in batch.skipped {
                report.account_note(
                    &account,
                    &skipped.candidate,
                    "SKIPPED",
                    format!("{}: {}", skipped.code, skipped.detail),
                );
            }
        }
        let mut dropped = BTreeSet::new();
        for grant in batch.grants {
            let Some(intent_id) = grant
                .plan
                .intents
                .first()
                .map(|intent| intent.intent_id().as_str().to_owned())
            else {
                continue;
            };
            let atr = last
                .get(grant.draft.candidate_id.instrument_id())
                .and_then(|view| entry_atr(view));
            let mut seq = self.seq;
            let opened = self.manage.open_entry(
                &EntryOpening {
                    plan: &grant.plan,
                    draft: &grant.draft,
                    atr,
                    starter: Some(&grant.starter),
                    playbook: None,
                    take_profit: None,
                    ticket: None,
                    stop: grant.initial_stop,
                },
                self.composition.boot.calendar(market),
                &mut seq,
                at,
            );
            match opened {
                Ok(opened) => {
                    self.seq = seq;
                    self.absorb(opened, at, gathered, report);
                    gathered.entries.push(grant.plan);
                }
                Err(error) => {
                    report.refuse("manage.open_entry", error.code(), &error);
                    dropped.insert(intent_id);
                }
            }
        }
        Ok(())
    }

    /// Step ⑥: bars, marks, the clock, the kill switch and the human
    /// protective commands of the lots already open, under one set of gates.
    fn manage_step(
        &mut self,
        host: &HostService,
        views: &[TruthView],
        reads: &[AccountRead],
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<()> {
        let now_ns = at.decision_at_ns();
        let gates = self.gates(host, reads, now_ns)?;
        report.add_blocks = gates
            .accounts
            .iter()
            .filter(|(_, account)| !account.add_blocks.is_empty())
            .map(|(id, account)| (id.clone(), account.add_blocks.clone()))
            .collect();
        let holding: BTreeSet<String> = self
            .manage
            .lots()
            .filter(|lot| !lot.state().phase().is_terminal())
            .map(|lot| lot.state().instrument_id().as_str().to_owned())
            .collect();

        // §7-1 ⑤ first: a lot leaving on an adverse filing does not wait
        // behind a take-profit the lattice would rest in the same tick. Every
        // open lot of each account is judged on its instrument's filings as
        // the account's sources hold them (`manage::judge::disclosure`).
        let open: BTreeSet<String> = self
            .manage
            .lots()
            .filter(|lot| !lot.state().phase().is_terminal())
            .map(|lot| lot.position_id().to_owned())
            .collect();
        self.disclosure_exits.retain(&open);
        for read in reads {
            let account = read.key.account_id().to_owned();
            let market = read.key.market();
            let calendar = self.composition.boot.calendar(market);
            let session = calendar.session_state(now_ns).ok();
            let mut seq = self.seq;
            let result = self
                .manage
                .on_disclosure(&account, session, calendar, &gates, &mut seq, at);
            self.manage_result(
                "manage.on_disclosure",
                result,
                seq,
                &account,
                at,
                gathered,
                report,
            );
        }

        // The KR manage regime of each held name's board index (SB-56, `forecast_inputs.rs`
        // "Boards"), read once per index per tick; a name whose board is not stated reads none
        // (KR only — the US has no defined one).
        let mut kr_regimes: BTreeMap<String, Option<_>> = BTreeMap::new();
        for (instrument, view) in last_views(views) {
            if !holding.contains(instrument) {
                continue;
            }
            let Some(account) = self.account_of(view.market) else {
                continue;
            };
            let regime = if view.market == MarketId::Kr
                && let Ok((index, rule)) = self.regime_index(MarketId::Kr, instrument, now_ns)
            {
                *kr_regimes.entry(index).or_insert_with_key(|index| {
                    benchmark_regime_on(
                        &self.bars,
                        index,
                        self.composition.boot.calendar(MarketId::Kr),
                        now_ns,
                        rule,
                    )
                    .and_then(|reading| reading.manage_regime())
                })
            } else {
                None
            };
            let context = ForecastContext {
                regime,
                sector_strength: self
                    .screen_of(instrument, view.market, now_ns)
                    .and_then(|screen| sector_strength(&screen.sector)),
            };
            let mut seq = self.seq;
            let result = self.manage.on_bar(
                view,
                &self.bars,
                self.composition.boot.calendar(view.market),
                &gates,
                &context,
                &mut seq,
                at,
            );
            self.manage_result("manage.on_bar", result, seq, &account, at, gathered, report);
        }

        let prints = CapabilityId(PRINTS.to_owned());
        let mut marked = BTreeSet::new();
        for view in views {
            if !holding.contains(view.instrument.as_str()) {
                continue;
            }
            let Some(fact) = view.facts.get(&prints) else {
                continue;
            };
            if !marked.insert((view.instrument.clone(), fact.occurred_at_ns, fact.revision)) {
                continue;
            }
            let Some(close) = fact.values.get("close") else {
                continue;
            };
            let price = match Price::new(close.raw(), close.scale()) {
                Ok(price) => price,
                Err(error) => {
                    report.refuse("manage.on_mark", "PRICE_REFUSED", &error);
                    continue;
                }
            };
            let Some(account) = self.account_of(view.market) else {
                continue;
            };
            let mut seq = self.seq;
            let result = self.manage.on_mark(
                &Mark {
                    fact,
                    price,
                    session: view.session,
                    delivery_seq: view.delivery_seq,
                },
                self.composition.boot.calendar(view.market),
                &gates,
                &mut seq,
                at,
            );
            self.manage_result(
                "manage.on_mark",
                result,
                seq,
                &account,
                at,
                gathered,
                report,
            );
        }

        // 정민님 결정 ⑦: each held instrument's extended sessions — an
        // after-hours breach sells in the session the broker takes orders in
        // (`manage::judge::ext`). F-6: the tape is refreshed on every tick, a
        // bucket read again when its `CURRENT` moved; a failed read is each
        // session's own (`ExtendedTape::Unreadable` without a minute).
        let days: Vec<(MarketId, NaiveDate)> = [MarketId::Kr, MarketId::Us]
            .into_iter()
            .map(|m| (m, local_datetime(now_ns, market_tz(m)).date_naive()))
            .collect();
        // OVERHAUL-1103 D10: before the open, the seated candidates' pre-open prices beside the
        // lots' (`runner/resting.rs`, the pre-open read).
        let mut read_for = holding.clone();
        read_for.extend(self.pre_open_watched(now_ns));
        let _unreadable_in_each_session = self.extended.refresh(&days, &read_for);
        // Keyed by the market's code: MarketId has no Ord.
        let held: BTreeMap<(&'static str, String), MarketId> = self
            .manage
            .lots()
            .filter(|lot| !lot.state().phase().is_terminal())
            .map(|lot| {
                let market = lot.account().market();
                (
                    (
                        market.code(),
                        lot.state().instrument_id().as_str().to_owned(),
                    ),
                    market,
                )
            })
            .collect();
        for ((_, instrument), market) in held {
            let sessions = self.extended.sessions(market, &instrument, now_ns);
            let Some(account) = self.account_of(market) else {
                continue;
            };
            for session in sessions.into_iter().flatten() {
                // Each session its own window: KRX's and NXT's after-markets overlap from
                // 16:00, so the window open at the instant may be the other's (lead 6e D7).
                let window = super::manage::ext_session_of(session.session_kind).and_then(|kind| {
                    crate::execution::extended_hours::window(
                        self.composition.boot.calendar(market),
                        kind,
                        session.session_date,
                    )
                });
                let mut seq = self.seq;
                // The calendar is borrowed per call (as manage.on_mark does): held across the
                // loop it would outlive manage_result's &mut self (E0502).
                let result = self.manage.on_extended(
                    &ExtendedMark {
                        market,
                        instrument: &instrument,
                        session_kind: session.session_kind,
                        session_date: session.session_date,
                        tape: &session.tape,
                        generation: session.generation,
                        window,
                    },
                    self.composition.boot.calendar(market),
                    &gates,
                    &mut seq,
                    at,
                );
                self.manage_result(
                    "manage.on_extended",
                    result,
                    seq,
                    &account,
                    at,
                    gathered,
                    report,
                );
            }
        }

        self.close_confirm(&gates, at, gathered, report)?;

        for read in reads {
            let account = read.key.account_id().to_owned();
            let mut seq = self.seq;
            let result = self.manage.on_clock(
                self.composition.boot.calendar(read.key.market()),
                &gates,
                &mut seq,
                at,
            );
            self.manage_result(
                "manage.on_clock",
                result,
                seq,
                &account,
                at,
                gathered,
                report,
            );
            // 자동매매 OFF (a pause) and the daily loss hold withdraw the account's automatic
            // resting buys and hold its automatic adds, as a scoped kill of each automatic
            // strategy it holds would (owner 2026-10-21); a person's lots are untouched.
            let mut scopes = read.view.kill_scopes.clone();
            let held = read
                .new_risk
                .as_ref()
                .err()
                .is_some_and(|why| why.starts_with(DAILY_LOSS_LIMIT));
            if read.view.paused || held {
                scopes.extend(
                    self.manage
                        .lots()
                        .filter(|lot| {
                            lot.account().account_id() == account
                                && !lot.state().phase().is_terminal()
                        })
                        .map(|lot| lot.state().pin().management_owner_strategy().to_owned())
                        .filter(|strategy| strategy != super::human::HUMAN_MANUAL)
                        .map(|strategy| format!("STRATEGY:{strategy}")),
                );
            }
            let mut seq = self.seq;
            let result = self.manage.on_kill_scoped(
                &account,
                read.view.kill.blocks_new_risk(),
                &scopes,
                &mut seq,
                at,
            );
            self.manage_result(
                "manage.on_kill",
                result,
                seq,
                &account,
                at,
                gathered,
                report,
            );
            // A re-arm latch a scope hold set (before only an account kill latched) goes back on
            // where the account's kill switch never engaged (audit 11-01, 정민님 '권장대로').
            if !read.view.kill.blocks_new_risk()
                && host.kill_never_engaged(&account).unwrap_or(false)
            {
                let mut seq = self.seq;
                let result = self.manage.release_scope_latches(&account, &mut seq, at);
                self.manage_result(
                    "manage.release_scope_latches",
                    result,
                    seq,
                    &account,
                    at,
                    gathered,
                    report,
                );
            }
            // SB-48 D2: a draining host withdraws the account's resting buys
            // (never its sells); asked once, the rest of the drain is quiet.
            if read.view.draining {
                let mut seq = self.seq;
                let result = self.manage.on_drain(&account, &mut seq, at);
                self.manage_result(
                    "manage.on_drain",
                    result,
                    seq,
                    &account,
                    at,
                    gathered,
                    report,
                );
            }
        }

        // What a person's protective handoff whose sell was refused waits on (lead 6e 10-15):
        // the durable statement now, read once.
        let waits = match host.human_handoff_waits() {
            Ok(waits) => Some(waits),
            Err(error) => {
                report.refuse("manage.on_protect", "HUMAN_HANDOFFS_NOT_READ", &error);
                None
            }
        };
        for handoff in host.unresolved_protect_handoffs()? {
            let Some(read) = reads
                .iter()
                .find(|read| read.key.account_id() == handoff.account_id)
            else {
                continue;
            };
            let quantity = match Qty::new(handoff.quantity.raw(), handoff.quantity.scale()) {
                Ok(quantity) => quantity,
                Err(error) => {
                    report.refuse("manage.on_protect", "QUANTITY_REFUSED", &error);
                    continue;
                }
            };
            let sell = match handoff.order.as_ref().map(human_sell).transpose() {
                Ok(sell) => sell,
                Err(error) => {
                    report.refuse("manage.on_protect", "PRICE_REFUSED", &error);
                    continue;
                }
            };
            let request = ProtectRequest {
                command_id: handoff.command_id.clone(),
                position_id: handoff.position.position_id.clone(),
                quantity,
                expires_at_ns: handoff.expires_at_ns,
                sell,
            };
            let session = self
                .composition
                .boot
                .calendar(read.key.market())
                .session_state(now_ns)
                .ok();
            let mut seq = self.seq;
            let result = self.manage.on_protect(
                &request,
                session,
                self.composition.boot.calendar(read.key.market()),
                &gates,
                &mut seq,
                at,
            );
            self.manage_result(
                "manage.on_protect",
                result,
                seq,
                &handoff.account_id,
                at,
                gathered,
                report,
            );
            // The sell its command issued was refused and the command waits on its own
            // (`ManageRuntime::protect_refusal`): stated durably — restated when its code or its
            // detail changes, not for each new sell — until a fill, a reconcile or its TTL resolves
            // the handoff (`human_handoff_waits`; the receipt's `WAITING`, 84).
            if let Some(waits) = &waits
                && let Some((intent, refusal)) = self
                    .manage
                    .protect_refusal(&handoff.position.position_id, &handoff.command_id)
            {
                fn head(cause: &str) -> &str {
                    cause.split_once(": ").map_or(cause, |(head, _)| head)
                }
                let (code, cause) = super::manage::refusal_wait(refusal, intent);
                let changed = waits.get(&handoff.command_id).is_none_or(|waited| {
                    waited.code != code || head(&waited.cause) != head(&cause)
                });
                if changed {
                    gathered.human_waits.push(HumanWait {
                        command_id: handoff.command_id.clone(),
                        code,
                        cause,
                    });
                }
            }
        }
        Ok(())
    }

    /// `STRATEGY.md` §7-1 조기청산 ③ and §4-1's close judgement of `X`
    /// (`manage.rs` "Early exits", "Invalidation model"): in each market's
    /// closing window — KR: the closing call auction and the span a VI may
    /// extend it into; US: from the judgement instant, the regular session's
    /// dated completion less `manage::US_CLOSE_JUDGEMENT_LEAD_MINUTES`, to
    /// that completion (`manage::in_close_confirm_span`) — every instrument of
    /// the market holding a lot that froze a structural level and is not
    /// already leaving is shown its latest print — common truth's `OHLCV.S1`
    /// at the instant, which a restart restores with the truth projection —
    /// on every tick, so a held exit is tried again. Management judges each
    /// lot on its own window (a US lot only under §4-1, once, on the first
    /// tick at or after the instant). An instrument with no print to show is
    /// still reported to management (`on_close_unprinted`): a US instant
    /// without one is the day's `X_CONFIRM_NOT_READY`. Outside the windows
    /// nothing is read.
    fn close_confirm(
        &mut self,
        gates: &ManageGates,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<()> {
        for market in [MarketId::Kr, MarketId::Us] {
            self.close_confirm_market(market, gates, at, gathered, report)?;
        }
        Ok(())
    }

    /// [`Self::close_confirm`] for one market.
    fn close_confirm_market(
        &mut self,
        market: MarketId,
        gates: &ManageGates,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<()> {
        let now_ns = at.decision_at_ns();
        let calendar = self.composition.boot.calendar(market);
        let session = calendar.session_state(now_ns).ok();
        if !in_close_confirm_span(market, session, now_ns, calendar) {
            return Ok(());
        }
        let instruments: BTreeSet<String> = self
            .manage
            .lots()
            .filter(|lot| {
                lot.account().market() == market
                    && !lot.state().phase().is_terminal()
                    && lot.state().phase() != PositionPhase::Exiting
                    && lot.memory().entry_structure_lo().is_some()
                    // A US close is judged under §4-1 only.
                    && (market == MarketId::Kr
                        || self
                            .manage
                            .judges_invalidation(lot.state().pin().package_hash()))
            })
            .map(|lot| lot.state().instrument_id().as_str().to_owned())
            .collect();
        if instruments.is_empty() {
            return Ok(());
        }
        let Some(account) = self.account_of(market) else {
            return Ok(());
        };
        let prints = CapabilityId(PRINTS.to_owned());
        for instrument in instruments {
            let view = self
                .composition
                .view(market, &instrument, 0, now_ns)
                .map_err(composition)?;
            let print = view.facts.get(&prints);
            let price = match print.and_then(|fact| fact.values.get("close")) {
                None => Err("no print of the instrument"),
                Some(close) => match Price::new(close.raw(), close.scale()) {
                    Ok(price) => Ok(price),
                    Err(error) => {
                        report.refuse("manage.on_close_confirm", "PRICE_REFUSED", &error);
                        Err("the print's price is refused")
                    }
                },
            };
            let (Some(fact), Ok(price)) = (print, price) else {
                // §4-1 US: the judgement instant with nothing to judge is
                // recorded NOT_READY, never passed in silence; KR waits for
                // the next print as before.
                if market != MarketId::Us {
                    continue;
                }
                let why = price.err().unwrap_or("no print of the instrument");
                let mut seq = self.seq;
                let result = self.manage.on_close_unprinted(
                    market,
                    &instrument,
                    view.session,
                    self.composition.boot.calendar(market),
                    gates,
                    &mut seq,
                    at,
                    why,
                );
                self.manage_result(
                    "manage.on_close_unprinted",
                    result,
                    seq,
                    &account,
                    at,
                    gathered,
                    report,
                );
                continue;
            };
            let mut seq = self.seq;
            let result = self.manage.on_close_confirm(
                &Mark {
                    fact,
                    price,
                    session: view.session,
                    delivery_seq: view.delivery_seq,
                },
                self.composition.boot.calendar(market),
                gates,
                &mut seq,
                at,
            );
            self.manage_result(
                "manage.on_close_confirm",
                result,
                seq,
                &account,
                at,
                gathered,
                report,
            );
        }
        Ok(())
    }

    /// Takes one management call's answer: its batch, or its refusal.
    #[allow(clippy::too_many_arguments)]
    fn manage_result(
        &mut self,
        stage: &str,
        result: std::result::Result<ManageBatch, ManageError>,
        seq: u64,
        account: &str,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) {
        match result {
            Ok(batch) => {
                self.seq = seq;
                self.absorb(batch, at, gathered, report);
            }
            Err(error) => {
                if self
                    .account(account)
                    .is_some_and(|held| held.mode.is_real_money())
                {
                    report.live_manage_refused = true;
                }
                report.refuse(stage, error.code(), &error);
            }
        }
    }

    /// Each broker account's session row due at `now` (FIX-1025 B4, `lot_notes.rs`): the
    /// session's first complete broker read after its regular close — a balance answer received
    /// at or after the close of its own date's session — stated once, never replaced by a later
    /// read; an answer that cannot make a complete row is stated when its reason changes
    /// (`BROKER_TOTAL_NOT_STATED`), never a row of zeros. A date the calendar cannot answer for
    /// has no row. A KIS 모의 US session's row waits for KIS's overnight batch (07:45 KST of the
    /// next KST weekday — a Friday's on Monday, read on New York's Sunday and given to the last
    /// completed session, [`day_row_session`] — the 주문가능현금 still five minutes) and for
    /// execd to hold no order of the account working —
    /// the runtime's `open_orders` of the account, asked only then (an unreadable answer waits).
    fn account_days(
        &mut self,
        host: &HostService,
        now: Time,
        report: &mut TickReport,
    ) -> Vec<stock_domain::sqlite::day_records::AccountDay> {
        let mut days = Vec::new();
        let accounts: Vec<(AccountKey, String, MarketId)> = self
            .accounts
            .iter()
            .filter(|account| !account.is_shadow())
            .map(|account| {
                (
                    account.key.clone(),
                    account.key.account_id().to_owned(),
                    account.key.market(),
                )
            })
            .collect();
        for (key, account, market) in accounts {
            let Some(cash) = host.broker_cash(&account) else {
                continue;
            };
            let Some(balance) = cash.balance.as_ref() else {
                continue;
            };
            let calendar = self.composition.boot.calendar(market);
            let Some(session) = day_row_session(calendar, market, balance.as_of_ns) else {
                continue;
            };
            // A read from before the close is not the session's (`NoteBook::account_day` holds
            // every piece of the row to the close too).
            if now.unix_ns < session.close_ns || balance.as_of_ns < session.close_ns {
                continue;
            }
            // Execd holds an order of the account working (its runtime copy): the US row waits.
            let working = || {
                !host
                    .working_orders(&key)
                    .is_ok_and(|orders| orders.is_empty())
            };
            match self.notes.account_day(
                cash,
                &session.date.format("%Y-%m-%d").to_string(),
                session.close_ns,
                working,
            ) {
                Ok(Some(row)) => days.push(row),
                Ok(None) => {}
                Err((fresh, why)) => {
                    if fresh {
                        report.broker_notes.push(BrokerNote {
                            account_id: account.clone(),
                            code: super::lot_notes::BROKER_TOTAL_NOT_STATED,
                            detail: why,
                        });
                    }
                }
            }
        }
        days
    }

    /// 정민님 2026-11-03 ("이거 증권사를 따라가야지"): the broker's holding of each open lot's pair
    /// for management ([`ManageRuntime::set_broker_positions`]) — a broker account's guarded
    /// stamp (`HostService::capital_view`: 보유수량 and 매입금액 both stated, none while a fill
    /// since or an unconfirmed order may make them differ), still valid at `now_ns`. Marked
    /// shared unless the lot is the account's one open lot of the pair and the durable ledger
    /// holds no other lot of it — the one-lot-per-pair rule of [`Runner::broker_restatements`].
    /// A person's mark on the lot itself is management's to read
    /// (`ManageMemory::system_alone`).
    fn state_broker_positions(&mut self, reads: &[AccountRead], now_ns: i64) {
        let mut positions = BTreeMap::new();
        for read in reads {
            if read.is_shadow() {
                continue;
            }
            let Some(truth) = read.view.broker_truth.as_ref() else {
                continue;
            };
            let account = read.key.account_id();
            for lot in self.manage.lots().filter(|lot| {
                lot.account().account_id() == account && !lot.state().phase().is_terminal()
            }) {
                let instrument = lot.state().instrument_id();
                let Some(stamp) = truth
                    .get(instrument.as_str())
                    .filter(|stamp| stamp.valid_until_ns >= now_ns)
                else {
                    continue;
                };
                let (Some(qty), Some(cost)) = (stamp.position_qty, stamp.position_cost) else {
                    continue;
                };
                let Ok(qty) = Qty::new(qty, 0) else {
                    continue;
                };
                let pair = self
                    .manage
                    .lots()
                    .filter(|other| {
                        other.account().account_id() == account
                            && other.state().instrument_id() == instrument
                            && !other.state().phase().is_terminal()
                    })
                    .count();
                let others: Vec<String> = read
                    .lots
                    .iter()
                    .filter(|held| {
                        held.instrument_id == *instrument && held.lot_id != *lot.lot_id()
                    })
                    .map(|held| held.position_id.clone())
                    .collect();
                let shared = if pair > 1 {
                    Some(format!("이 계좌에 이 종목의 열린 보유분 {pair}개"))
                } else if !others.is_empty() {
                    Some(format!(
                        "원장에 이 종목의 다른 보유분 {}",
                        others.join(", ")
                    ))
                } else {
                    None
                };
                positions.insert(
                    lot.position_id().to_owned(),
                    BrokerPosition {
                        qty,
                        cost,
                        observed_at_ns: stamp.observed_at_ns,
                        shared,
                    },
                );
            }
        }
        self.manage.set_broker_positions(positions);
    }

    /// 정민님 2026-11-03: the system lots of `account` — each its pair's only open lot — whose
    /// shares `truth`'s guarded broker holding has stated otherwise across
    /// [`DIVERGED_ANSWERS`](super::manage::DIVERGED_ANSWERS) distinct answers in a row spanning
    /// [`DIVERGED_SPAN_NS`](super::manage::DIVERGED_SPAN_NS) (a new `observed_at_ns` is a new
    /// answer; a tick re-reading the same one counts nothing), each
    /// with the escalation's detail, once an episode. A lot whose shares the broker's holding
    /// states again ends its episode; one closed or gone is forgotten. A stamp that states no
    /// quantity this tick (a fill since, an order unconfirmed) neither counts nor resets.
    fn diverged_lots(
        &mut self,
        account: &str,
        truth: &BTreeMap<String, crate::execution::BrokerTruthStamp>,
        now_ns: i64,
    ) -> Vec<(String, String)> {
        let mut due = Vec::new();
        let lots: Vec<(String, String, i64, usize)> = self
            .manage
            .lots()
            .filter(|lot| {
                lot.account().account_id() == account
                    && !lot.state().phase().is_terminal()
                    && lot.memory().origin() == LotOrigin::Auto
            })
            .map(|lot| {
                let instrument = lot.state().instrument_id();
                let pair = self
                    .manage
                    .lots()
                    .filter(|other| {
                        other.account().account_id() == account
                            && other.state().instrument_id() == instrument
                            && !other.state().phase().is_terminal()
                    })
                    .count();
                (
                    lot.position_id().to_owned(),
                    instrument.as_str().to_owned(),
                    lot.state().qty().raw(),
                    pair,
                )
            })
            .collect();
        let open: BTreeSet<&str> = self
            .manage
            .lots()
            .filter(|lot| !lot.state().phase().is_terminal())
            .map(|lot| lot.position_id())
            .collect();
        self.qty_diverged
            .retain(|position, _| open.contains(position.as_str()));
        for (position, instrument, held, pair) in lots {
            if pair != 1 {
                continue;
            }
            let Some((broker, observed_at_ns)) = truth
                .get(&instrument)
                .filter(|stamp| stamp.valid_until_ns >= now_ns)
                .and_then(|stamp| stamp.position_qty.map(|qty| (qty, stamp.observed_at_ns)))
            else {
                continue;
            };
            if broker == held {
                self.qty_diverged.remove(&position);
                continue;
            }
            let entry = self.qty_diverged.entry(position.clone()).or_default();
            if entry.last_at_ns == Some(observed_at_ns) {
                continue;
            }
            entry.last_at_ns = Some(observed_at_ns);
            let first_at_ns = *entry.first_at_ns.get_or_insert(observed_at_ns);
            entry.answers = entry.answers.saturating_add(1);
            if entry.answers >= super::manage::DIVERGED_ANSWERS
                && observed_at_ns.saturating_sub(first_at_ns) >= super::manage::DIVERGED_SPAN_NS
                && !entry.escalated
            {
                entry.escalated = true;
                let (outside, side) = if broker > held {
                    (broker - held, "장부 밖")
                } else {
                    (held - broker, "증권사에 없는")
                };
                due.push((
                    position,
                    format!(
                        "증권사 보유 {broker}주, 보유분 장부 {held}주 — {side} {outside}주가 \
                         증권사 답 {}번 연속 그대로임({instrument})",
                        entry.answers
                    ),
                ));
            }
        }
        due
    }

    /// ④¾ FIX-1025 A10 (정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"; lead decisions
    /// (a)–(c)): every broker account's ledger takes the broker's answer as its books, each part
    /// only while the answer can state it as the ledger counts it.
    ///
    /// * Lots (a): a lot whose pair the broker's guarded answer states (`HostService::capital_view`:
    ///   shares and cost, none while a fill since or an unconfirmed order may make it differ)
    ///   takes that holding as its book — the reducer's (`ManageRuntime::restate_from_broker`) and
    ///   the durable ledger's (an `execution_restatements` `LOT_BOOK` row), the ledger only where
    ///   the reducer took it. One lot per pair: a pair the runner holds in two lots, or the ledger
    ///   in another lot, is named, not restated; a lot the ledger has no fill of yet is not one.
    /// * Fees (c): the broker's fees and tax of the day (`fees_today`) divided over the day's fills
    ///   by notional (`LOT_FEE` rows); an answer that states none (KIS 모의 해외), or a 0 from a
    ///   venue whose 0 states nothing ([`stated_day_fees`]: KIS 모의 국내 after its day reset),
    ///   leaves each fill its own fee, stated once a day (`BROKER_FEES_NOT_STATED`).
    /// * Cash (b): the ledger's free cash set to the broker's orderable cash less the buys sent
    ///   since that answer ([`broker_free_cash`], the figure the view's cash already is — a
    ///   `CASH` row), while the broker reads are fresh and the cash usable — so the durable
    ///   admission (`judge_orders`, `reserve`) judges the broker's cash.
    ///
    /// Fees and cash wait while an order of the account is not settled as of the answer
    /// (`HostService::instruments_unsettled_since`) or anything moved since it (in the ledger's
    /// own transaction). A refusal is stated once, until it changes. Returns whether the ledger
    /// moved.
    fn broker_restatements(
        &mut self,
        host: &mut HostService,
        reads: &[AccountRead],
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> bool {
        use crate::execution::Restatement;
        let now_ns = at.decision_at_ns();
        let mut moved = false;
        let mut refusals: BTreeMap<String, (String, &'static str, String)> = BTreeMap::new();
        for read in reads {
            if read.is_shadow() {
                continue;
            }
            let account = read.key.account_id().to_owned();
            let refuse = |refusals: &mut BTreeMap<String, (String, &'static str, String)>,
                          key: String,
                          why: String| {
                refusals.insert(key, (account.clone(), "BROKER_RESTATE_REFUSED", why));
            };
            let Some(cash) = host.broker_cash(&account).cloned() else {
                continue;
            };
            let Some(balance) = cash.balance.clone() else {
                continue;
            };
            let mut holdings: Vec<(String, Qty, Money)> = Vec::new();
            let mut books: Vec<(String, Restatement)> = Vec::new();
            if let Some(truth) = read.view.broker_truth.as_ref() {
                for lot in self.manage.lots().filter(|lot| {
                    lot.account().account_id() == account && !lot.state().phase().is_terminal()
                }) {
                    let instrument = lot.state().instrument_id();
                    let position = lot.position_id().to_owned();
                    // LIVE-3b: holdings lag never closes or shrinks a lot. An answer stating
                    // fewer shares than the book (less the pair's other lots' ledgers, as the
                    // sell ceiling reads it) is the first of two; only a later, distinct answer
                    // stating no more, with no fill of the pair since the first, counts
                    // (`confirm`). Until then the lot keeps its book, stop and protection.
                    let others: i64 = read
                        .lots
                        .iter()
                        .filter(|held| {
                            held.instrument_id == *instrument && held.lot_id != *lot.lot_id()
                        })
                        .map(|held| held.qty.raw())
                        .sum();
                    let short = truth
                        .get(instrument.as_str())
                        .filter(|stamp| stamp.valid_until_ns >= now_ns)
                        .and_then(|stamp| {
                            let held = stamp.position_qty?.saturating_sub(others).max(0);
                            Some((stamp.observed_at_ns, held))
                        })
                        .filter(|(_, held)| *held < lot.state().qty().raw());
                    if let Some((as_of_ns, broker)) = short {
                        let key = format!("{position}:short");
                        let settled_since = |first_ns: i64| {
                            let facts = crate::execution::BrokerBalanceFacts {
                                as_of_ns: first_ns,
                                ..balance.clone()
                            };
                            host.instruments_unsettled_since(&read.key, &facts)
                                .is_ok_and(|unsettled| !unsettled.contains(instrument.as_str()))
                        };
                        if let confirm::Confirm::Held {
                            first_as_of_ns,
                            first_qty,
                        } = self
                            .holding_confirm
                            .short(&key, as_of_ns, broker, settled_since)
                        {
                            refusals.insert(
                                key,
                                (
                                    account.clone(),
                                    "BROKER_HOLDING_SHORT_UNCONFIRMED",
                                    format!(
                                        "{instrument}: the broker's answer as of {first_as_of_ns} \
                                         states {first_qty} shares of the lot's, its book {} — \
                                         kept until an answer at least {} s later states no \
                                         more, with no fill of the pair since",
                                        lot.state().qty().raw(),
                                        confirm::CONFIRM_AFTER_NS / 1_000_000_000
                                    ),
                                ),
                            );
                            continue;
                        }
                    }
                    let pair = self
                        .manage
                        .lots()
                        .filter(|other| {
                            other.account().account_id() == account
                                && other.state().instrument_id() == instrument
                                && !other.state().phase().is_terminal()
                        })
                        .count();
                    let ledger: Vec<&OpenLot> = read
                        .lots
                        .iter()
                        .filter(|held| held.instrument_id == *instrument)
                        .collect();
                    let ledger = match (pair, ledger.as_slice()) {
                        // No fill of the lot is on the ledger yet: nothing to restate.
                        (_, []) => continue,
                        (1, [ledger]) if ledger.lot_id == *lot.lot_id() => *ledger,
                        _ => {
                            refuse(
                                &mut refusals,
                                position,
                                format!(
                                    "{instrument}: {pair} open lots here and {} on the ledger \
                                     — one lot per pair takes the broker's holding",
                                    ledger.len()
                                ),
                            );
                            continue;
                        }
                    };
                    // The guarded answer: none while it cannot state the pair (a fill since, an
                    // unconfirmed order, a row without a quantity) — waiting, not a refusal.
                    let Some(stamp) = truth
                        .get(instrument.as_str())
                        .filter(|stamp| stamp.valid_until_ns >= now_ns)
                    else {
                        continue;
                    };
                    let (Some(qty), Some(cost)) = (stamp.position_qty, stamp.position_cost) else {
                        continue;
                    };
                    let qty = match Qty::new(qty, 0) {
                        Ok(qty) => qty,
                        Err(error) => {
                            refuse(
                                &mut refusals,
                                position,
                                format!("{instrument}: the broker's holding {qty}: {error}"),
                            );
                            continue;
                        }
                    };
                    if cost.scale() != ledger.cost_basis.scale() {
                        refuse(
                            &mut refusals,
                            position,
                            format!(
                                "{instrument}: the broker's cost is at scale {}, the ledger's {}",
                                cost.scale(),
                                ledger.cost_basis.scale()
                            ),
                        );
                        continue;
                    }
                    // Only the lot's own shares are its book (LIVE-3, safety audit H1): a broker
                    // holding above them is another holder's (the owner's own, MANUAL_EXTERNAL) —
                    // never the lot's quantity, cost, 1R or stop size. Stated, not refused.
                    let attributed =
                        stock_position::attribute_broker_holding(lot.state(), qty, cost);
                    let (qty, cost) = match attributed {
                        Ok(own) => own,
                        Err(error) => {
                            refuse(
                                &mut refusals,
                                position,
                                format!("{instrument}: the lot's own shares: {error}"),
                            );
                            continue;
                        }
                    };
                    let held = stamp.position_qty.unwrap_or_default();
                    if held > qty.raw() {
                        refusals.insert(
                            format!("{position}:external"),
                            (
                                account.clone(),
                                "BROKER_HOLDING_EXTERNAL",
                                format!(
                                    "{instrument}: the broker holds {held} shares, the lot's own \
                                     fills account for {} — {} are not the lot's \
                                     (MANUAL_EXTERNAL)",
                                    qty.raw(),
                                    held - qty.raw()
                                ),
                            ),
                        );
                    }
                    holdings.push((position.clone(), qty, cost));
                    if (ledger.qty, ledger.cost_basis) != (qty, cost) {
                        books.push((
                            position,
                            Restatement::LotBook {
                                instrument: instrument.clone(),
                                lot_id: ledger.lot_id.clone(),
                                qty,
                                cost_basis: cost,
                            },
                        ));
                    }
                }
            }
            let mut refused: BTreeSet<String> = BTreeSet::new();
            if !holdings.is_empty() {
                let mut seq = self.seq;
                let result = self.manage.restate_from_broker(&holdings, &mut seq, now_ns);
                refused = match &result {
                    Ok((_, refused)) => {
                        for (position, why) in refused {
                            refuse(&mut refusals, position.clone(), why.clone());
                        }
                        refused
                            .iter()
                            .map(|(position, _)| position.clone())
                            .collect()
                    }
                    Err(_) => holdings
                        .iter()
                        .map(|(position, ..)| position.clone())
                        .collect(),
                };
                self.manage_result(
                    "manage.restate_from_broker",
                    result.map(|(batch, _)| batch),
                    seq,
                    &account,
                    at,
                    gathered,
                    report,
                );
            }
            // 정민님 2026-11-03: a system lot the broker's guarded answers keep stating at other
            // than its shares, after adoption and the restatement above had their answer.
            if let Some(truth) = read.view.broker_truth.as_ref() {
                let diverged = self.diverged_lots(&account, truth, now_ns);
                if !diverged.is_empty() {
                    let mut seq = self.seq;
                    let result = self.manage.escalate_diverged(&diverged, &mut seq, now_ns);
                    self.manage_result(
                        "manage.escalate_diverged",
                        result,
                        seq,
                        &account,
                        at,
                        gathered,
                        report,
                    );
                }
            }
            let mut statements: Vec<Restatement> = books
                .into_iter()
                .filter(|(position, _)| !refused.contains(position))
                .map(|(_, statement)| statement)
                .collect();
            // Fees and cash: only while every order of the account is settled as of the answer.
            let settled = |host: &HostService, as_of_ns: i64| {
                let facts = crate::execution::BrokerBalanceFacts {
                    as_of_ns,
                    ..balance.clone()
                };
                host.instruments_unsettled_since(&read.key, &facts)
                    .map(|unsettled| unsettled.is_empty())
            };
            let market = read.key.market();
            match stated_day_fees(read.venue, balance.fees_today) {
                Some(fees) => match settled(&*host, balance.as_of_ns) {
                    Ok(true) => {
                        if let Some(from_ns) = local_midnight_ns(market, balance.as_of_ns) {
                            statements.push(Restatement::DayFees { from_ns, fees });
                        }
                    }
                    Ok(false) => {}
                    Err(error) => {
                        refuse(&mut refusals, format!("{account}:fees"), error.to_string());
                    }
                },
                None => {
                    let day = local_date(market, balance.as_of_ns);
                    let why = if balance.fees_today.is_some() {
                        "states 금일제비용 0, which its venue answers once it resets the day's \
                         figures (KIS 모의투자, about 17:25 KST) — not a figure"
                    } else {
                        "states no fees and tax of the day"
                    };
                    refusals.insert(
                        format!("{account}:fees"),
                        (
                            account.clone(),
                            "BROKER_FEES_NOT_STATED",
                            format!(
                                "{account} {day}: the broker's answer ({}) {why} — each fill \
                                 keeps its own fee",
                                balance.source_tr
                            ),
                        ),
                    );
                }
            }
            if !statements.is_empty() {
                match host.restate(
                    &account,
                    &statements,
                    balance.as_of_ns,
                    &balance.source_tr,
                    now_ns,
                ) {
                    Ok(restated) => {
                        moved |= restated.written > 0;
                        for (n, why) in restated.refused.into_iter().enumerate() {
                            refuse(&mut refusals, format!("{account}:ledger:{n}"), why);
                        }
                    }
                    Err(error) => {
                        report.refuse("broker_restatements", "BROKER_RESTATE_NOT_WRITTEN", &error);
                    }
                }
            }
            // The cash, after the books and fees it is judged with.
            // Judged where the account read judged them (OVERHAUL-1103 item 2).
            let cash_reads_fresh = cash
                .reads
                .is_none_or(|reads| reads.fresh_at(read.reads_at_ns));
            if !(cash_reads_fresh && cash.usable_at(read.reads_at_ns)) {
                continue;
            }
            let Some(as_of_ns) = cash.as_of_ns else {
                continue;
            };
            match settled(&*host, as_of_ns) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    refuse(&mut refusals, format!("{account}:cash"), error.to_string());
                    continue;
                }
            }
            let free = match broker_free_cash(host, &read.key, &cash, read.view.scale) {
                Ok(free) => free,
                Err(why) => {
                    refuse(&mut refusals, format!("{account}:cash"), why);
                    continue;
                }
            };
            match host.restate(
                &account,
                &[Restatement::Cash { cash: free }],
                as_of_ns,
                &cash.source_tr,
                now_ns,
            ) {
                Ok(restated) => {
                    moved |= restated.written > 0;
                    for why in restated.refused {
                        refuse(&mut refusals, format!("{account}:cash"), why);
                    }
                }
                Err(error) => {
                    report.refuse("broker_restatements", "BROKER_RESTATE_NOT_WRITTEN", &error);
                }
            }
        }
        self.holding_confirm.end_pass();
        // A refusal is stated when it is new or changed, not on every tick it lasts.
        for (key, stated) in &refusals {
            if self.restate_refusals.get(key) != Some(stated) {
                let (account, code, why) = stated;
                report.broker_notes.push(BrokerNote {
                    account_id: account.clone(),
                    code,
                    detail: if key.contains(':') {
                        why.clone()
                    } else {
                        format!("{key}: {why}")
                    },
                });
            }
        }
        self.restate_refusals = refusals;
        moved
    }

    /// ④½ (`plan/LIVE.md` LIVE-12): every held lot's capital actions, from the ledger
    /// the price basis read (as knowable now) and the broker's last answer for the
    /// pair — applied to the position and, through the host, to the execution lots
    /// (`ManageRuntime::on_corporate_actions`). Returns whether the execution lots
    /// moved. What keeps adds blocked is left for [`Runner::gates`].
    fn corporate_actions(
        &mut self,
        host: &mut HostService,
        reads: &[AccountRead],
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> bool {
        use crate::composition::manage::{CorporateFacts, LotActionRequest};
        use crate::execution::LotActionOutcome;
        let now_ns = at.decision_at_ns();
        self.corporate_blocks.clear();
        let mut moved = false;
        for read in reads {
            let account = read.key.account_id().to_owned();
            let market = read.key.market();
            let mut facts = BTreeMap::new();
            // G2 safety audit 2 MED residual: a closed lot's rebuy watch in force is carried across
            // the actions too, so its instrument's are read.
            let watched = self.manage.rebuy_watch_instruments(&account, now_ns);
            for lot in self.manage.lots() {
                if lot.account().account_id() != account {
                    continue;
                }
                let instrument = lot.state().instrument_id().as_str().to_owned();
                if lot.state().phase().is_terminal() && !watched.contains(&instrument) {
                    continue;
                }
                let actions = match self
                    .price_basis()
                    .share_actions(market, &instrument, now_ns)
                {
                    None => None,
                    Some(Ok(actions)) => Some(actions),
                    Some(Err(error)) => {
                        report.refuse(
                            "corporate_actions",
                            "CORPORATE_ACTIONS_NOT_READ",
                            format!("{instrument}: {error}"),
                        );
                        None
                    }
                };
                // The broker's holding is the pair's: it confirms or derives a capital action
                // of one lot's shares only while that lot is the pair's one open lot.
                let single = self
                    .manage
                    .lots()
                    .filter(|other| {
                        other.account().account_id() == account
                            && other.state().instrument_id().as_str() == instrument
                            && !other.state().phase().is_terminal()
                    })
                    .count()
                    <= 1;
                let broker = read
                    .view
                    .broker_truth
                    .as_ref()
                    .and_then(|truth| truth.get(&instrument))
                    .cloned()
                    .map(|mut stamp| {
                        if !single {
                            stamp.position_qty = None;
                        }
                        stamp
                    });
                facts.insert(
                    (account.clone(), instrument),
                    CorporateFacts { actions, broker },
                );
            }
            if facts.is_empty() {
                continue;
            }
            let mut seq = self.seq;
            let mut applied = false;
            let mut apply =
                |request: &LotActionRequest| -> std::result::Result<LotActionOutcome, String> {
                    let instrument =
                        InstrumentId::new(request.instrument.clone()).map_err(|e| e.to_string())?;
                    let outcome = host
                        .apply_corporate_action(
                            &request.account,
                            &instrument,
                            &request.action_id,
                            request.revision,
                            &request.ex_date,
                            request.factor,
                            now_ns,
                        )
                        .map_err(|e| e.to_string())?;
                    applied |= matches!(outcome, LotActionOutcome::Applied { .. });
                    Ok(outcome)
                };
            let result = self
                .manage
                .on_corporate_actions(&facts, &mut apply, &mut seq, at);
            moved |= applied;
            let batch = result.map(|(batch, blocks)| {
                self.corporate_blocks.extend(blocks);
                batch
            });
            self.manage_result(
                "manage.on_corporate_actions",
                batch,
                seq,
                &account,
                at,
                gathered,
                report,
            );
        }
        moved
    }

    /// The instruments `read`'s account holds: its lots here and the ones its books list.
    fn held_instruments(&self, read: &AccountRead) -> BTreeSet<String> {
        let account = read.key.account_id();
        self.manage
            .lots()
            .filter(|lot| lot.account().account_id() == account)
            .map(|lot| lot.state().instrument_id().as_str().to_owned())
            .chain(
                read.lots
                    .iter()
                    .map(|lot| lot.instrument_id.as_str().to_owned()),
            )
            .collect()
    }

    fn gates(
        &mut self,
        host: &HostService,
        reads: &[AccountRead],
        now_ns: i64,
    ) -> Result<ManageGates> {
        let mut accounts = BTreeMap::new();
        let mut draining = false;
        // Each open lot's `gate.freeze` row is this reading's, whole (every call reads every
        // account's lots): a restarted runner states what a running one does.
        self.lot_freezes.clear();
        // The M1 receipt of every account's held instruments, by session (`rest_coverage.rs`):
        // each market's date and its previous session. A bucket it could not read leaves its
        // instruments' receipt to their bars and older statements — a quiet minute reads not
        // received yet, never no trade.
        let receipt_days: Vec<(MarketId, NaiveDate)> = [MarketId::Kr, MarketId::Us]
            .into_iter()
            .flat_map(|market| {
                let today = local_datetime(now_ns, market_tz(market)).date_naive();
                let previous =
                    super::derive_acc::walk(self.composition.boot.calendar(market), today, false);
                previous
                    .into_iter()
                    .chain([today])
                    .map(move |day| (market, day))
            })
            .collect();
        let receipt_held: BTreeSet<String> = reads
            .iter()
            .flat_map(|read| self.held_instruments(read))
            .collect();
        let _unread_left_to_bars = self.rest_coverage.refresh(&receipt_days, &receipt_held);
        for read in reads {
            draining |= read.view.draining;
            let market = read.key.market();
            let account = read.key.account_id();
            // The capital base's market values (lead 46 2026-10-13).
            let marked = self.marked_holdings(&read.view, now_ns);
            let held = self.held_instruments(read);
            let mut instruments = BTreeMap::new();
            let mut add_blocks = BTreeMap::new();
            // FLOW-1018 §1-1 (G2 strategy audit H3, lead 10-18): the held instruments a junk rule
            // holds for now — every new buy of their lots holds (g12ja), management does not.
            let junk_blocks: BTreeMap<String, String> = self
                .junk_holds(market, held.iter().map(String::as_str), now_ns)
                .into_iter()
                .map(|(instrument, hold)| (instrument, format!("{}: {}", hold.rule, hold.detail)))
                .collect();
            let mut untradable = BTreeSet::new();
            let mut capital_actions = BTreeMap::new();
            let mut sources = Sources::default();
            let acc_inputs = self.derivation.as_ref().map(Derivation::acc_inputs);
            let mut oldest_minute: Option<i64> = None;
            for instrument in held {
                let quote = self.quotes.quote(market, &instrument, now_ns)?;
                let polled = self.polled_of(market, &instrument, now_ns);
                // The feature layer's inputs of the instrument (`AccountGates::sources`).
                let vi = (market == MarketId::Kr)
                    .then(|| self.quotes.vi_source(market, &instrument, now_ns));
                self.gate_sources(
                    &mut sources,
                    market,
                    &instrument,
                    (quote, vi, polled.clone()),
                    now_ns,
                );
                // FLOW-1018 §1-7 '구현 10-18 — 프로필': the held lot's story run (its stock grade and
                // the promotion read it, as an entry's card does) and its trade flow by minute (a
                // strong band's CVD confirmation) — a flow read that fails is handed as its error,
                // never as no flow, and holds nothing else of the lot.
                self.story_source(&mut sources, market, &instrument, now_ns);
                let flow = self
                    .quotes
                    .minute_flow(market, &instrument, now_ns)
                    .map_err(|error| error.to_string());
                sources.set_minute_flow(market, &instrument, flow);
                // G2 strategy audit M4: today's past-session profiles the derivation holds for the
                // instrument (its intraday setups' time-of-day RVOL) — a strong band's volume
                // confirmation on an intraday lane is the time-of-day one; none set is said so.
                if let Some(tod) = self.held_tod_profiles(market, &instrument, now_ns) {
                    sources.set_tod_profiles(market, &instrument, tod);
                }
                for &(_, day) in receipt_days.iter().filter(|(of, _)| *of == market) {
                    let newest_bar_end = self
                        .bars
                        .completed(&instrument, Timeframe::M1)
                        .filter(|bar| {
                            local_datetime(bar.bar.ts_ns(), market_tz(market)).date_naive() == day
                        })
                        .map(|bar| bar.provenance.occurred_at_ns)
                        .max();
                    if let Some(through) = self.rest_coverage.received_through(
                        market,
                        day,
                        &instrument,
                        newest_bar_end,
                        now_ns,
                    ) {
                        sources.set_m1_received_through(market, &instrument, day, through);
                    }
                }
                if let Some(first) = self.bars.completed(&instrument, Timeframe::M1).next() {
                    let start = first.bar.ts_ns();
                    oldest_minute = Some(oldest_minute.map_or(start, |held| held.min(start)));
                }
                // A planned add is new risk: the A11 and A16 gates the planner
                // holds a new entry to hold it too (`plan.rs` gate 3).
                match disclosure::entry_gate(
                    acc_inputs,
                    &polled,
                    &self.receipts_of(market, &instrument, now_ns),
                    self.composition.boot.calendar(market),
                    market,
                    &instrument,
                    now_ns,
                ) {
                    DisclosureGate::NotApplicable | DisclosureGate::Clear { .. } => {}
                    DisclosureGate::Blocked { source, hit } => {
                        // O-30c: a pending cash merger leads with the desk's sentence.
                        let lead = stock_strategy::disclosure::cash_merger_sentence(&hit)
                            .map_or_else(String::new, |sentence| format!("{sentence} · "));
                        add_blocks.insert(
                            instrument.clone(),
                            format!(
                                "DISCLOSURE_BLOCK: {lead}{} in {source} (A11)",
                                hit.describe()
                            ),
                        );
                    }
                    DisclosureGate::Unknown { reason } => {
                        add_blocks.insert(
                            instrument.clone(),
                            format!("DISCLOSURE_UNKNOWN: {reason} (A11)"),
                        );
                    }
                }
                if !add_blocks.contains_key(&instrument) {
                    match self.designation_gate(market, &instrument, now_ns) {
                        DesignationGate::NotApplicable | DesignationGate::Clear { .. } => {}
                        DesignationGate::Blocked { blocks, .. } => {
                            add_blocks.insert(
                                instrument.clone(),
                                format!("DESIGNATION_BLOCK: {} (A16)", blocks.join(",")),
                            );
                        }
                        // A replay with no observation at all: as the planner.
                        DesignationGate::Unknown {
                            observed: false, ..
                        } if read.mode == ExecutionMode::Replay => {}
                        DesignationGate::Unknown { reason, .. } => {
                            add_blocks.insert(
                                instrument.clone(),
                                format!("DESIGNATION_UNKNOWN: {reason} (A16)"),
                            );
                        }
                    }
                }
                // §4-1 약화 · §7-1c: a 감자·유증 filing since a lot's entry
                // freezes the lot's new legs — every send held here, the
                // resting ones withdrawn by the clock (`warn_freeze`) — and the
                // lot is kept (`disclosure.rs` `ExitMemo::freeze_trigger`).
                let mut warn_freeze = false;
                for lot in self.manage.lots() {
                    if lot.account().account_id() != account
                        || lot.state().instrument_id().as_str() != instrument
                        || lot.state().phase().is_terminal()
                    {
                        continue;
                    }
                    let Some((source, hit, others)) = self.disclosure_exits.freeze_trigger(
                        lot.position_id(),
                        acc_inputs,
                        &polled,
                        self.composition.boot.calendar(market),
                        market,
                        &instrument,
                        lot.memory().entry_date(),
                        now_ns,
                    ) else {
                        continue;
                    };
                    add_block(
                        &mut add_blocks,
                        &instrument,
                        &format!(
                            "DISCLOSURE_WARN_FREEZE: {} in {source} (§7-1c)",
                            hit.describe()
                        ),
                    );
                    warn_freeze = true;
                    // The lot's `gate.freeze` row (design §14-2): frozen, by this filing since its
                    // receipt.
                    self.lot_freezes.insert(
                        lot.position_id().to_owned(),
                        LotFreeze {
                            filing: hit.filing.clone(),
                            receipt_date: hit.date,
                            title: hit.title.clone(),
                            category: hit.classification.category.to_owned(),
                            severity: hit.classification.severity,
                            source,
                            others,
                        },
                    );
                }
                instruments.insert(
                    instrument.clone(),
                    InstrumentGates {
                        truth_fresh: read.view.fresh_instruments.contains(&instrument),
                        market_event_ns: self.market_events.get(&instrument).copied(),
                        quote: quote_state(quote, now_ns, read.policy.quote_max_age_ns),
                        book: quote,
                        // The planner's own ADV source (`InstrumentFacts::adv_turnover`,
                        // `forecast_inputs::indicator_adv`) at the lot's price scale.
                        adv_turnover: self
                            .manage
                            .lots()
                            .find(|lot| lot.state().instrument_id().as_str() == instrument)
                            .map(|lot| lot.state().avg_price().scale())
                            .and_then(|scale| {
                                self.adv_turnover(market, &instrument, scale, now_ns)
                            }),
                        // The collector's polled KRX VI state (`vi.rs`); the US
                        // has none.
                        vi: self.quotes.vi(market, &instrument, now_ns),
                        // 2026-10-28 (item 6, the coordinator's F): the lowest X of the instrument's
                        // open candidates whose entry is ARMED or TRIGGERED — a non-structural exit
                        // waits on it while it is under the price, one M15 bar a session.
                        entry_live_x: self
                            .scan
                            .candidates()
                            .open_for_instrument(&instrument)
                            .iter()
                            .filter(|record| {
                                matches!(
                                    record.entry(),
                                    Some(EntryState::Armed | EntryState::Triggered)
                                )
                            })
                            .filter_map(|record| {
                                record
                                    .scenario()
                                    .and_then(|scenario| scenario.coordinates().structure_floor())
                            })
                            .min_by_key(|x| x.raw()),
                        warn_freeze,
                        // D-5-BAND-MANAGE: the same daily limits the planner's
                        // entries carry.
                        price_band: self.price_band(market, &instrument, now_ns),
                    },
                );
            }
            // A paper account adds only in what its tradable list holds.
            if !read.is_shadow() {
                for instrument in instruments.keys() {
                    if !self.tradable(account, instrument) {
                        untradable.insert(instrument.clone());
                        add_blocks.entry(instrument.clone()).or_insert_with(|| {
                            format!("PAPER_NOT_TRADABLE: {instrument} is not on the account's tradable list")
                        });
                    }
                }
            }
            // A capital action of a held lot unresolved (LIVE-12): adds hold — said
            // beside any other block of the instrument, never in place of it.
            for ((owner, instrument), why) in &self.corporate_blocks {
                if owner == account {
                    add_block(&mut add_blocks, instrument, why);
                    add_block(&mut capital_actions, instrument, why);
                }
            }
            // A provisional capital action whose shares the broker has not delivered
            // (observed since its ex-date): a sell asks for no more than the broker
            // holds. The holding is the account's; one lot per pair is what holds it.
            // G3 8th audit A-1 F-A (lead 10-19): a frozen lot (its books contradicted) sells
            // only protectively, and no more than the broker's latest holding either. Safety
            // recheck MED 2 and 3: that holding less the pair's other open lots' ledgers
            // (another lot's shares are not this one's to sell), and only from an answer
            // observed since the freeze and still valid; without one, the ledger alone, said.
            // FIX-1025 A10 (정민님 2026-10-25: the broker's holding is the answer): every lot,
            // whatever its state, sells no more than the broker's holding of the pair less
            // the pair's other lots' ledgers, from a broker answer still valid that states
            // one (`HostService::capital_view`: none while the pair's orders are unsettled).
            let mut sell_ceilings: BTreeMap<String, Qty> = BTreeMap::new();
            let mut frozen_ledger_only: BTreeMap<String, String> = BTreeMap::new();
            for lot in self
                .manage
                .lots()
                .filter(|lot| lot.account().account_id() == account)
            {
                let instrument = lot.state().instrument_id();
                let stamp = read
                    .view
                    .broker_truth
                    .as_ref()
                    .and_then(|truth| truth.get(instrument.as_str()));
                let provisional = stamp.and_then(|stamp| {
                    lot.state()
                        .rebases()
                        .iter()
                        .filter(|r| r.status == stock_position::RebaseStatus::Provisional)
                        .map(|r| r.ex_date)
                        .max()
                        .and_then(|newest| {
                            crate::execution::share_actions::midnight_of(market, newest)
                        })
                        .and_then(|(_, boundary)| {
                            stamp
                                .position_qty
                                .filter(|_| stamp.observed_at_ns >= boundary)
                        })
                });
                let others: i64 = read
                    .lots
                    .iter()
                    .filter(|other| {
                        other.instrument_id == *instrument && other.lot_id != *lot.lot_id()
                    })
                    .map(|other| other.qty.raw())
                    .sum();
                // LIVE-3b: a holding below the lot's book caps its sell only once a second
                // answer confirmed it (step ④¾, `confirm`): a lagging answer never stops a
                // protective exit short.
                let short_confirmed = self
                    .holding_confirm
                    .confirmed(&format!("{}:short", lot.position_id()));
                let held = stamp
                    .filter(|stamp| stamp.valid_until_ns >= now_ns)
                    .and_then(|stamp| stamp.position_qty)
                    .map(|held| held.saturating_sub(others).max(0))
                    .filter(|held| short_confirmed || *held >= lot.state().qty().raw());
                let frozen = if lot.memory().contradicted() {
                    match frozen_sell_ceiling(
                        stamp,
                        others,
                        lot.memory().contradicted_at_ns(),
                        now_ns,
                    ) {
                        Ok(available) => Some(available),
                        Err(why) => {
                            frozen_ledger_only.insert(lot.lot_id().as_str().to_owned(), why);
                            None
                        }
                    }
                } else {
                    None
                };
                let Some(broker) = provisional.into_iter().chain(frozen).chain(held).min() else {
                    continue;
                };
                if broker >= lot.state().qty().raw() {
                    continue;
                }
                if let Ok(ceiling) = Qty::new(broker.max(0), 0) {
                    sell_ceilings.insert(lot.lot_id().as_str().to_owned(), ceiling);
                }
            }
            // LIVE-12 3b: what this session's prices are judged against for a capital
            // action a held lot has not taken — the instrument's stored close of the
            // prior session and the broker's last answer; none for a lot re-based since
            // that close. A lot whose prices are suspected holds its adds.
            let today = chrono::DateTime::from_timestamp_nanos(now_ns)
                .with_timezone(&stock_data::calendar::market_tz(market))
                .date_naive();
            let today32 = stock_analysis::time::date32(today);
            let session_start =
                crate::execution::share_actions::midnight_of(market, today32).map(|(_, at)| at);
            let mut corporate_watch = BTreeMap::new();
            for lot in self.manage.lots() {
                if lot.account().account_id() != account || lot.state().phase().is_terminal() {
                    continue;
                }
                let instrument = lot.state().instrument_id().as_str();
                if let Some(since) = lot.memory().ca_suspect_since() {
                    let why = format!(
                        "CORPORATE_ACTION_SUSPECTED: this session's prices suspected of a capital action the lot has not taken (since {since})"
                    );
                    add_block(&mut add_blocks, instrument, &why);
                    add_block(&mut capital_actions, instrument, &why);
                }
                let Some(session_start_ns) = session_start else {
                    continue;
                };
                let Some(prior) = self
                    .bars
                    .completed(instrument, Timeframe::D1)
                    .filter(|bar| {
                        stock_analysis::price_basis::bar_date(market, bar.bar.ts_ns()) < today32
                    })
                    .last()
                else {
                    continue;
                };
                let prior_date = stock_analysis::price_basis::bar_date(market, prior.bar.ts_ns());
                if lot.state().rebases().iter().any(|r| r.ex_date > prior_date) {
                    continue;
                }
                let Some(prior_session) = stock_analysis::time::date_of(prior_date) else {
                    continue;
                };
                let calendar = self.composition.boot.calendar(market);
                let previous_session = (1..=14)
                    .filter_map(|back| today.checked_sub_days(chrono::Days::new(back)))
                    .find(|day| calendar.is_open_day(*day) == Some(true));
                // The pair's holding is one lot's shares only while it is the pair's one open
                // lot (FIX-1025 A10).
                let single = self
                    .manage
                    .lots()
                    .filter(|other| {
                        other.account().account_id() == account
                            && other.state().instrument_id().as_str() == instrument
                            && !other.state().phase().is_terminal()
                    })
                    .count()
                    <= 1;
                let broker = read
                    .view
                    .broker_truth
                    .as_ref()
                    .and_then(|truth| truth.get(instrument))
                    .filter(|_| single)
                    .and_then(|stamp| stamp.position_qty.map(|qty| (qty, stamp.observed_at_ns)));
                corporate_watch.insert(
                    lot.lot_id().as_str().to_owned(),
                    crate::composition::manage::CorporateWatch {
                        prior_close: prior.bar.close(),
                        prior_session,
                        previous_session,
                        session_date: today,
                        session_start_ns,
                        broker,
                    },
                );
            }
            let new_risk_block = if self.exits_first {
                // The last commit was refused: this tick carries exits and
                // cancels only, so a buy that may have been the cause cannot
                // keep a protective exit from going out again.
                Some("exits first: the last commit was refused".to_owned())
            } else if let Err(why) = &read.new_risk {
                // A paper account without usable broker cash or tradable
                // list: its adds hold, its exits do not read either.
                Some(format!("paper new risk NOT_READY: {why}"))
            } else {
                read.view.blocks_new_risk().then(|| {
                    format!(
                        "kill {:?}, paused {}, clock blocks {}, draining {}",
                        read.view.kill,
                        read.view.paused,
                        read.view.clock_blocks_new_risk,
                        read.view.draining
                    )
                })
            };
            self.account_sources(
                &mut sources,
                market,
                &read.view,
                (read.policy.quote_max_age_ns, oldest_minute),
                now_ns,
            );
            let exposure = exposure_by_instrument(&read.view);
            let buy_commission = match &read.policy.fees {
                FeeSchedule::Kr(model) => model.commission_rate(),
                FeeSchedule::Us(model) => model.commission_rate(),
            };
            accounts.insert(
                account.to_owned(),
                AccountGates {
                    account_revision: read.view.account_revision,
                    money_scale: read.view.scale,
                    position_revisions: read
                        .lots
                        .iter()
                        .map(|lot| (lot.lot_id.as_str().to_owned(), lot.position_revision))
                        .collect(),
                    ledger_qty: read
                        .lots
                        .iter()
                        .map(|lot| (lot.lot_id.as_str().to_owned(), lot.qty))
                        .collect(),
                    sell_ceilings,
                    frozen_ledger_only,
                    corporate_watch,
                    instruments,
                    sources,
                    untradable,
                    capital_actions,
                    new_risk_block,
                    add_blocks,
                    junk_blocks,
                    freeze_filings: self
                        .manage
                        .lots()
                        .filter(|lot| lot.account().account_id() == account)
                        .filter_map(|lot| {
                            self.lot_freezes
                                .get(lot.position_id())
                                .map(|freeze| (lot.position_id().to_owned(), freeze.filings()))
                        })
                        .collect(),
                    cash_available: Some(read.view.cash_available),
                    buy_commission: Some(buy_commission),
                    capital_base: exposure
                        .as_ref()
                        .and_then(|_| capital_base(&read.view, &marked)),
                    per_instrument_cap_ppm: Some(read.policy.limits.per_instrument_ppm()),
                    exposure_by_instrument: exposure.unwrap_or_default(),
                    unquoted_adds: self.mode == ExecutionMode::Replay,
                    // D-7: the broker answers — its cash usable (`paper_cash`);
                    // a tradable list not yet known is not the venue's, nor OFF.
                    order_capable: read.order_capable,
                    // ⑦: KIS 모의투자 takes no after-hours order (lead 6e
                    // 2026-10-14); the Shadow venue prices the extended tape.
                    extended_orders: read.is_shadow(),
                    // FLOW-1018 §1-9 (lead 10-19: the venue's kind, not the mode): Toss refuses a
                    // buy of a pair beside a working sell of it (409); KIS and Shadow take both.
                    opposite_buy_refused: read
                        .venue
                        .is_some_and(stock_execution::BrokerVenue::refuses_buy_beside_sell),
                    live_caps: read.policy.live_caps.clone(),
                },
            );
        }
        Ok(ManageGates {
            writer_fenced: host.snapshot().fenced,
            draining,
            accounts,
        })
    }

    // ── the commit ───────────────────────────────────────────────────────────

    /// The candidate and position rows this tick changed.
    fn rows(&mut self, gathered: &Gathered) -> Result<(Vec<CandidateCommit>, Vec<PositionCommit>)> {
        let candidates = changed_candidates(
            self.scan.candidates(),
            &self.committed,
            &self.candidate_versions,
            &mut self.settled_candidates,
        );
        let mut positions = Vec::with_capacity(gathered.positions.len());
        for position_id in &gathered.positions {
            let lot = self.manage.lot(position_id).ok_or_else(|| {
                composition(format!(
                    "management changed {position_id} and holds no such lot"
                ))
            })?;
            positions.push(PositionCommit {
                position_id: position_id.clone(),
                account_id: lot.account().account_id().to_owned(),
                lot_id: lot.lot_id().clone(),
                state: lot.state().clone(),
                sidecar: lot
                    .sidecar()
                    .map_err(|error| composition(format!("{}: {error}", error.code())))?,
                applied_cursor: lot.applied_cursor(),
                expected_row_version: self.position_versions.get(position_id).copied(),
            });
        }
        Ok((candidates, positions))
    }

    /// The tick's commit: what it changed, the plans protective first, and the execution cursor
    /// when it moved (`runner_cursor`, generation 29).
    fn commit_of(
        &self,
        tick_seq: u64,
        rows: (Vec<CandidateCommit>, Vec<PositionCommit>),
        execution_cursor: u64,
        gathered: &mut Gathered,
    ) -> TickCommit {
        let mut plans = protective_first(std::mem::take(&mut gathered.exits));
        plans.append(&mut gathered.entries);
        TickCommit {
            tick_seq,
            issued_seq: self.seq,
            execution_cursor: (execution_cursor != self.execution_cursor)
                .then_some(execution_cursor),
            candidates: rows.0,
            families: std::mem::take(&mut gathered.families),
            allocations: std::mem::take(&mut gathered.allocations),
            positions: rows.1,
            plans,
            cancels: std::mem::take(&mut gathered.cancels),
            holds: std::mem::take(&mut gathered.holds),
            human: std::mem::take(&mut gathered.human),
            human_waits: std::mem::take(&mut gathered.human_waits),
            judge_view: std::mem::take(&mut gathered.judge_view),
            day: crate::execution::DayRecords::default(),
        }
    }

    /// A code in the reason registry's text form (`CODE` or `CODE{name=value,…}`, the form
    /// nests no braces) as the code and its arguments by name — what a recorded code's
    /// `manage_hold_record` row keeps as its reason and its detail's `args`.
    fn registry_parts(text: &str) -> (&str, serde_json::Map<String, serde_json::Value>) {
        let Some((code, body)) = text.split_once('{') else {
            return (text, serde_json::Map::new());
        };
        let args = body
            .trim_end_matches('}')
            .split(',')
            .filter_map(|pair| pair.split_once('='))
            .map(|(name, value)| (name.to_owned(), serde_json::Value::from(value)))
            .collect();
        (code, args)
    }

    /// A management hold as its `manage_hold_record` row: the lot's account,
    /// instrument and candidate, the tick's instant, the next ordinal of the
    /// lot's holds this tick, and the detail object — management's sentence
    /// as `text`, and the leg, the intent and the amounts (decimal strings in
    /// the account's currency) where it stated them. `None` when no managed
    /// lot has the id.
    #[allow(clippy::too_many_arguments)]
    fn hold_record(
        &self,
        position_id: &str,
        cause: Cause,
        reason: &str,
        text: Option<&str>,
        evidence: &HoldEvidence,
        decided_at_ns: i64,
        gathered: &Gathered,
    ) -> Option<HoldRecord> {
        let lot = self.manage.lot(position_id)?;
        let ordinal = gathered
            .holds
            .iter()
            .filter(|hold| hold.position_id == position_id && hold.decided_at_ns == decided_at_ns)
            .count();
        let mut detail = serde_json::Map::new();
        if let Some(text) = text {
            detail.insert("text".to_owned(), text.into());
        }
        if let Some(leg) = &evidence.leg {
            detail.insert("leg".to_owned(), leg.as_str().into());
        }
        if let Some(intent_id) = &evidence.intent_id {
            detail.insert("intent_id".to_owned(), intent_id.as_str().into());
        }
        if let Some(error) = evidence.error {
            detail.insert("error".to_owned(), error.into());
        }
        if !evidence.amounts.is_empty() {
            let market = lot.account().market();
            detail.insert("currency".to_owned(), currency_of(market).into());
            detail.insert(
                "amounts".to_owned(),
                evidence
                    .amounts
                    .iter()
                    .map(|(name, money)| {
                        (
                            (*name).to_owned(),
                            serde_json::Value::from(crate::composition::valuation::decimal(
                                i128::from(money.raw()),
                                money.scale(),
                            )),
                        )
                    })
                    .collect::<serde_json::Map<_, _>>()
                    .into(),
            );
        }
        Some(HoldRecord {
            position_id: position_id.to_owned(),
            account_id: lot.account().account_id().to_owned(),
            instrument_id: lot.state().instrument_id().as_str().to_owned(),
            candidate_id: lot.memory().candidate_id().as_str().to_owned(),
            decided_at_ns,
            ordinal: u32::try_from(ordinal).unwrap_or(u32::MAX),
            cause: cause.code().to_owned(),
            reason: reason.to_owned(),
            detail: detail.into(),
        })
    }

    /// The held lots whose `judge_view` statement (generation 26, design §14-2) is not what was
    /// last committed: every lot the runtime holds is stated again at `now_ns` — its machines'
    /// part of the sidecar, its rungs, the warn freeze the gates read, what the effector kept of
    /// its decisions (each machine's last decision and its waits) — and each row keeps the
    /// instant it was last decided at while it states the same, so a lot is written only when
    /// something it states changed (its memory, a rung, the freeze, a table). A closed lot, or one
    /// the runtime no longer holds, goes with its rows. Lots in position-id order; rows in machine
    /// order, their JSON with sorted keys: one state is one byte string (a replay compares rows).
    ///
    /// A lot whose rows cannot be stated (its memory does not split, a machine no loaded table
    /// judges, a row off the table's contract — `judge_view::check`, which the commit holds the
    /// whole tick to; safety audit #7 2.7) keeps the rows last committed and is refused into the
    /// report (`JUDGE_VIEW_UNSTATED`): no decision reads `judge_view`, so the display never
    /// holds the tick — a lot's own sidecar write is the hard stop it always was (`rows`).
    fn judge_view_changes(&self, now_ns: i64, report: &mut TickReport) -> Vec<JudgeViewSubject> {
        let tables = self.manage.table_hashes();
        let mut subjects = Vec::new();
        let mut held = BTreeSet::new();
        for lot in self.manage.lots() {
            let id = lot.position_id();
            held.insert(id);
            let committed = self.judge_views.get(id);
            let rows = if lot.state().phase().is_terminal() {
                Vec::new()
            } else {
                let mut rows = match lot.judge_view(
                    &tables,
                    self.lot_freezes.get(id),
                    self.manage.traces(id),
                    now_ns,
                ) {
                    Ok(rows) => rows,
                    Err(error) => {
                        report.refuse(
                            "judge_view",
                            "JUDGE_VIEW_UNSTATED",
                            format!("{id}: {}: {error}", error.code()),
                        );
                        continue;
                    }
                };
                if let Some(why) = rows
                    .iter()
                    .find_map(|row| crate::service::durable::judge_view::check(row).err())
                {
                    report.refuse("judge_view", "JUDGE_VIEW_UNSTATED", format!("{id}: {why}"));
                    continue;
                }
                if let Some(committed) = committed {
                    for row in &mut rows {
                        let before = committed
                            .iter()
                            .find(|before| before.machine == row.machine);
                        if let Some(before) = before
                            && before.same_statement(row)
                        {
                            row.decided_at_ns = before.decided_at_ns;
                        }
                    }
                }
                rows
            };
            if committed.map_or(rows.is_empty(), |committed| *committed == rows) {
                continue;
            }
            subjects.push(JudgeViewSubject {
                entity_kind: JudgeEntityKind::Lot,
                entity_id: id.to_owned(),
                rows,
            });
        }
        for id in self.judge_views.keys() {
            if !held.contains(id.as_str()) {
                subjects.push(JudgeViewSubject {
                    entity_kind: JudgeEntityKind::Lot,
                    entity_id: id.clone(),
                    rows: Vec::new(),
                });
            }
        }
        subjects
    }

    /// What a committed tick stated of the judgment layer is what the next compares with.
    fn judge_view_committed(&mut self, subjects: Vec<JudgeViewSubject>) {
        for subject in subjects {
            if subject.rows.is_empty() {
                self.judge_views.remove(&subject.entity_id);
            } else {
                self.judge_views.insert(subject.entity_id, subject.rows);
            }
        }
    }

    /// A committed tick's bookkeeping.
    fn committed(
        &mut self,
        tick_seq: u64,
        receipt: &TickReceipt,
        candidates: &[CandidateCommit],
        positions: &[PositionCommit],
    ) {
        self.tick_seq = tick_seq;
        self.committed_seq = self.seq;
        for commit in candidates {
            let id = commit.record.id.as_str().to_owned();
            if let Some(version) = receipt.candidate_versions.get(&id) {
                self.candidate_versions.insert(id.clone(), *version);
            }
            self.committed.insert(id, commit.record.clone());
        }
        for commit in positions {
            if let Some(version) = receipt.position_versions.get(&commit.position_id) {
                self.position_versions
                    .insert(commit.position_id.clone(), *version);
            }
        }
    }

    /// A tick no commit took (module doc, "Refusals"): the decision inputs it
    /// applied wait for the next tick that is not exits first, and the next
    /// tick is. A tick that decided nothing (`undecided`: exits first, or
    /// catching up) leaves what was deferred before it waiting.
    fn defer(&mut self, decisions: Option<InjectedWire>, undecided: bool) {
        if !undecided {
            self.pending = decisions.filter(|decisions| !decisions.is_empty());
        }
        self.exits_first = true;
    }

    /// Restores what the generation-9 snapshot holds — the scan, management,
    /// the sequence and tick cursors, the Families and the rows' versions —
    /// from `runner_state`. Until it succeeds, every tick starts with it.
    fn resync(&mut self, host: &HostService) -> Result<()> {
        self.resync_due = true;
        let state = host.runner_state()?;
        self.scan = restore_scan(&self.active, &self.capabilities, &state)?;
        let planned: BTreeSet<String> = self
            .accounts
            .iter()
            .map(|account| account.key.account_id().to_owned())
            .collect();
        self.manage = restore_manage(&self.active, &state, &planned)?;
        self.manage
            .set_primary_accounts(primary_accounts(&self.accounts));
        self.seq = state.issued_seq;
        self.committed_seq = state.issued_seq;
        self.tick_seq = state.last_tick_seq;
        self.families = families_of(&state);
        self.committed = committed_records(&state);
        self.settled_candidates.clear();
        self.candidate_versions = candidate_versions(&state);
        self.position_versions = position_versions(&state);
        self.judge_views = judge_views_of(&state);
        self.resync_due = false;
        Ok(())
    }
}

impl ReadinessSource for Runner {
    /// The composition's readiness (`CALENDAR_LOADED`, `COMMON_TRUTH_HEALTH`),
    /// asked at `now` on common truth's clock.
    fn observe(&mut self, kind: ServiceKind, now: Time) -> Result<Vec<ConditionStatement>> {
        self.composition.observe(kind, truth_time(now))
    }
}

// ── boot helpers ─────────────────────────────────────────────────────────────

/// The restore books a boot reads off the lake alone — the reference rows (`derive_reference.rs`),
/// the corporate-action price basis (`derive_basis.rs`), the DAT-24 inputs (`runner_inputs.rs`)
/// and the US regime bases' bars with the KR sector lanes (`regime_basis.rs`) — each built and
/// refreshed at the boot's instant exactly as the boot built it, on threads of their own (one
/// per book, [`RestoreInputs::read`]) beside the history, the daily backfill, the derivation and
/// the sources, which none of them reads (DESK-1101 P3-4: 2026-11-01 the four took 1.7 + 13.5 +
/// 18.7 + 3.2 s after a 63 s backfill, one after the other). The boot takes them where it took
/// each before, in the same order.
struct RestoreBooks {
    references: Option<ReferenceBook>,
    price_basis: Option<PriceBasisBook>,
    lake_inputs: LakeInputs,
    regime_basis: RegimeBasisBook,
}

/// What [`RestoreBooks`] are read from: the deployment's lakes and regime table, the boot's
/// markets and their boot calendars, owned so a thread can take them.
struct RestoreInputs {
    analysis_lake: Option<PathBuf>,
    lake_root: Option<PathBuf>,
    features_lake: Option<PathBuf>,
    regime_table: Option<RegimeBasisTable>,
    markets: Vec<MarketId>,
    /// US then KR, each when the boot trades it: the order the boot refreshed them in.
    calendars: Vec<(MarketId, std::sync::Arc<dyn MarketCalendar + Send + Sync>)>,
}

/// [`RestoreBooks`] being read on their thread, or read on the boot's own when none started.
enum RestoreBooksRead {
    Reading(std::thread::JoinHandle<RestoreBooks>),
    Read(Box<RestoreBooks>),
}

impl RestoreInputs {
    fn of(config: &RunnerConfig, markets: &[MarketId], boot: &BootInputs) -> RestoreInputs {
        RestoreInputs {
            analysis_lake: config.derivations.analysis_lake.clone(),
            lake_root: config.lake_root.clone(),
            features_lake: config.derivations.features_lake.clone(),
            regime_table: config.derivations.regime_basis.clone(),
            markets: markets.to_vec(),
            calendars: [MarketId::Us, MarketId::Kr]
                .into_iter()
                .filter(|market| markets.contains(market))
                .map(|market| (market, boot.calendar_handle(market)))
                .collect(),
        }
    }

    /// The books at `now`, each built and refreshed as the boot did it before — each on a
    /// thread of its own (DESK-1101 P3-4: one after another they took 1.7 + 13.5 + 18.7 + 3.2 s
    /// alone, and 68 s beside the 2026-11-02 backfill's threads, 31 s past it). The four read
    /// the lake only and nothing of one another: no book is shared, and the price basis reads
    /// no process cache (the runner's book never shares the desk's lineage). Each book's own
    /// time is said once (`SHADOW_RESTORE_BOOKS`).
    fn read(self, now: Time) -> RestoreBooks {
        let started = std::time::Instant::now();
        let markets = self.markets.as_slice();
        let references = || {
            timed(|| {
                self.analysis_lake.clone().map(|root| {
                    let mut book = ReferenceBook::from_lake(root);
                    let _reported_by_the_first_probe = book.refresh(markets, now.unix_ns);
                    book
                })
            })
        };
        let price_basis = || {
            timed(|| {
                self.lake_root.clone().map(|root| {
                    let mut basis = PriceBasisBook::from_lake(root);
                    let _reported_by_the_first_probe = basis.refresh(markets, now.unix_ns);
                    basis
                })
            })
        };
        let lake_inputs = || {
            timed(|| {
                let mut inputs =
                    LakeInputs::from_lake(self.lake_root.clone(), self.features_lake.clone())
                        .with_analysis_lake(self.analysis_lake.clone());
                let _reported_by_the_first_probe = inputs.refresh(markets, now.unix_ns);
                inputs
            })
        };
        let regime_basis = || {
            timed(|| {
                let mut basis =
                    RegimeBasisBook::new(self.lake_root.clone(), self.regime_table.clone());
                for (market, calendar) in &self.calendars {
                    // The US bases' bars; KR reads only its sector lanes, while the table's
                    // approval stands (`regime_basis.rs`, "Sector indexes").
                    let _reported_by_the_first_probe = match market {
                        MarketId::Us => basis.refresh(calendar.as_ref(), now.unix_ns),
                        MarketId::Kr => {
                            basis.refresh_market(MarketId::Kr, calendar.as_ref(), now.unix_ns)
                        }
                    };
                }
                basis
            })
        };
        let (
            (references, references_ms),
            (price_basis, price_basis_ms),
            (lake_inputs, lake_inputs_ms),
            (regime_basis, regime_basis_ms),
        ) = std::thread::scope(|scope| {
            let references = Beside::start(scope, "boot-restore-references", &references);
            let price_basis = Beside::start(scope, "boot-restore-price-basis", &price_basis);
            let lake_inputs = Beside::start(scope, "boot-restore-lake-inputs", &lake_inputs);
            let regime_basis = Beside::start(scope, "boot-restore-regime-basis", &regime_basis);
            (
                references.join(),
                price_basis.join(),
                lake_inputs.join(),
                regime_basis.join(),
            )
        });
        eprintln!(
            "{}",
            serde_json::json!({
                "event": "SHADOW_RESTORE_BOOKS",
                "references_ms": references_ms,
                "price_basis_ms": price_basis_ms,
                "lake_inputs_ms": lake_inputs_ms,
                "regime_basis_ms": regime_basis_ms,
                "wall_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            })
        );
        RestoreBooks {
            references,
            price_basis,
            lake_inputs,
            regime_basis,
        }
    }
}

impl RestoreBooks {
    /// Starts reading the books of `config` for `markets` at `now`, on the calendars of `boot`.
    fn spawn(
        config: &RunnerConfig,
        markets: &[MarketId],
        boot: &BootInputs,
        now: Time,
    ) -> RestoreBooksRead {
        let inputs = RestoreInputs::of(config, markets, boot);
        match std::thread::Builder::new()
            .name("boot-restore-books".into())
            .spawn(move || inputs.read(now))
        {
            Ok(handle) => RestoreBooksRead::Reading(handle),
            // No thread: the same reads, here.
            Err(_) => {
                RestoreBooksRead::Read(Box::new(RestoreInputs::of(config, markets, boot).read(now)))
            }
        }
    }
}

impl RestoreBooksRead {
    /// The books, once read; a panic of the reading thread is the boot's.
    fn join(self) -> RestoreBooks {
        match self {
            RestoreBooksRead::Read(books) => *books,
            RestoreBooksRead::Reading(handle) => handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        }
    }
}

/// What `read` gives, and the milliseconds it took.
fn timed<T>(read: impl FnOnce() -> T) -> (T, u64) {
    let started = std::time::Instant::now();
    let read = read();
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    (read, ms)
}

/// One boot read on a thread of a scope ([`RestoreInputs::read`]), or read at once on the
/// calling thread when no thread could be started.
enum Beside<'scope, T> {
    Reading(std::thread::ScopedJoinHandle<'scope, T>),
    Read(T),
}

impl<'scope, T: Send + 'scope> Beside<'scope, T> {
    /// `read` started on a thread named `name` of `scope`.
    fn start<'env, F>(
        scope: &'scope std::thread::Scope<'scope, 'env>,
        name: &str,
        read: &'scope F,
    ) -> Beside<'scope, T>
    where
        F: Fn() -> T + Sync,
    {
        match std::thread::Builder::new()
            .name(name.to_owned())
            .spawn_scoped(scope, read)
        {
            Ok(handle) => Beside::Reading(handle),
            Err(_) => Beside::Read(read()),
        }
    }

    /// What it read; a panic of its thread is the caller's.
    fn join(self) -> T {
        match self {
            Beside::Read(read) => read,
            Beside::Reading(handle) => handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        }
    }
}

fn insert_source(
    sources: &mut BTreeMap<String, Slot>,
    name: String,
    source: Feed,
    daily: Option<DailySlot>,
) -> Result<()> {
    if sources.contains_key(&name) {
        return Err(HostError::Contract("a source is named twice"));
    }
    sources.insert(
        name,
        Slot {
            source,
            next: 0,
            head: None,
            watermark_ns: None,
            daily,
        },
    );
    Ok(())
}

impl Slot {
    /// Replaces the slot's bytes with a daily feed's other generation or
    /// month, spliced at the watermark ([`DailyFeed`]).
    fn replace(&mut self, source: Box<dyn MarketSource>, daily: DailySlot) -> Result<()> {
        self.source = Feed::Pinned(source);
        self.daily = Some(daily);
        self.splice_at_watermark().map(drop)
    }

    /// Takes the slot's bytes from the start and skips every fact below the
    /// watermark — applied under this name already, from other bytes; the
    /// first fact at or above it waits as the head, until it is due. Returns
    /// what it skipped.
    fn splice_at_watermark(&mut self) -> Result<Vec<RuntimeInput>> {
        self.next = 0;
        self.head = None;
        let mut skipped = Vec::new();
        while let Some(input) = self.source.next(FAR).map_err(composition)? {
            let applied = matches!(
                (&input, self.watermark_ns),
                (RuntimeInput::Fact { fact }, Some(mark)) if fact.available_at_ns < mark
            );
            if !applied {
                self.head = Some(input);
                break;
            }
            self.next += 1;
            skipped.push(input);
        }
        Ok(skipped)
    }
}

/// A daily feed's source at `now` (module doc of [`DailyFeed`]): the month's
/// partition, or the month before's while the month holds no committed
/// generation yet.
/// A daily generation's rows withheld as provisional (`lake_daily.rs`, "A
/// provisional row"), said once per generation opened — rows and sessions.
fn log_provisional(name: &str, partition: &str, provisional: &[(String, NaiveDate)]) {
    if provisional.is_empty() {
        return;
    }
    let mut sessions: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    for (_, session) in provisional {
        *sessions.entry(*session).or_default() += 1;
    }
    eprintln!(
        "{}",
        serde_json::json!({
            "event": "DAILY_ROW_PROVISIONAL",
            "source": name,
            "partition": partition,
            "rows": provisional.len(),
            "sessions": sessions
                .iter()
                .map(|(session, rows)| format!("{session}:{rows}"))
                .collect::<Vec<_>>(),
        })
    );
}

fn open_daily(
    root: &Path,
    feed: &DailyFeed,
    calendar: &dyn MarketCalendar,
    now: Time,
) -> Result<(LakeDailySource, DailySlot)> {
    for month in months_of(feed.market, now.unix_ns)? {
        let partition = daily_partition(feed.market, month)?;
        if current_generation(root, &partition)?.is_none() {
            continue;
        }
        let source = LakeDailySource::open(
            root,
            &partition,
            &feed.route,
            feed.provider.clone(),
            feed.ingest,
            calendar,
            &feed.instruments,
        )
        .map_err(composition)?;
        let generation = source.provenance().generation;
        return Ok((
            source,
            DailySlot {
                feed: feed.clone(),
                partition,
                generation,
                follows: true,
            },
        ));
    }
    Err(composition(format!(
        "daily feed {}: neither this month's nor last month's partition holds a committed          generation",
        feed.market
    )))
}

/// Pin the preceding month alongside the active one at boot. A month can
/// contain just one completed session; history in BarStore alone cannot
/// prove the provider's recovery streak in common truth. These are genuine
/// source facts with their original PIT clocks and generation provenance,
/// delivered, journaled and resumed through the ordinary bounded drain.
/// No prior partition is required when absent, and the fallback active
/// partition must never be opened a second time.
fn open_daily_previous(
    root: &Path,
    feed: &DailyFeed,
    calendar: &dyn MarketCalendar,
    now: Time,
    active_partition: &str,
) -> Result<Option<(LakeDailySource, DailySlot)>> {
    let [_, previous] = months_of(feed.market, now.unix_ns)?;
    let partition = daily_partition(feed.market, previous)?;
    if partition == active_partition || current_generation(root, &partition)?.is_none() {
        return Ok(None);
    }
    let source = LakeDailySource::open(
        root,
        &partition,
        &feed.route,
        feed.provider.clone(),
        feed.ingest,
        calendar,
        &feed.instruments,
    )
    .map_err(composition)?;
    let generation = source.provenance().generation;
    Ok(Some((
        source,
        DailySlot {
            feed: feed.clone(),
            partition,
            generation,
            follows: false,
        },
    )))
}

/// [`TickReport::watch_excluded`]'s code: a watch claim the §2 gate refused (lead 08 2026-10-14).
pub const WATCH_UNIVERSE_EXCLUDED: &str = "WATCH_UNIVERSE_EXCLUDED";

/// The junk filter's day census (G2 strategy audit M11, [`Runner::fold_junk_census`]): by
/// (market code, session), the market and each judged instrument's latest class
/// (`junk_filter::census_class`).
type JunkCensus = BTreeMap<(&'static str, NaiveDate), (MarketId, BTreeMap<String, &'static str>)>;

/// One instrument's §2 verdict for the watch list ([`Runner::judge_watch`]).
#[derive(Clone, Debug)]
struct WatchGate {
    /// The completed session it was judged on.
    session: NaiveDate,
    /// The gate admitted it.
    admitted: bool,
}

/// [`Runner::judge_watch`]'s pass, its inputs injected: each of `wanted` (instrument → market
/// and claim source) is judged by `judge` on `session_of(market)`, unless `cache` holds a
/// verdict of that session already; a name no longer wanted leaves `cache`, as does one whose
/// market places no session now. Returns the refusals judged in this pass — so each instrument
/// is said once per session ([`TickReport::watch_excluded`]).
fn watch_gate_pass(
    cache: &mut BTreeMap<String, WatchGate>,
    wanted: BTreeMap<String, (MarketId, &'static str)>,
    session_of: impl Fn(MarketId) -> Option<NaiveDate>,
    mut judge: impl FnMut(&str, MarketId, NaiveDate) -> std::result::Result<(), (&'static str, String)>,
) -> Vec<UniverseExclusion> {
    cache.retain(|instrument, _| wanted.contains_key(instrument));
    let mut refused = Vec::new();
    for (instrument, (market, source)) in wanted {
        let Some(session) = session_of(market) else {
            cache.remove(&instrument);
            continue;
        };
        if cache
            .get(&instrument)
            .is_some_and(|held| held.session == session)
        {
            continue;
        }
        let verdict = judge(&instrument, market, session);
        if let Err((code, detail)) = &verdict {
            refused.push(UniverseExclusion {
                instrument: instrument.clone(),
                strategy: source.to_owned(),
                session,
                code: WATCH_UNIVERSE_EXCLUDED,
                detail: format!("{code}:{detail}"),
            });
        }
        cache.insert(
            instrument,
            WatchGate {
                session,
                admitted: verdict.is_ok(),
            },
        );
    }
    refused
}

/// The claims of `claims` whose instrument the §2 gate admitted on its latest judged session
/// ([`watch_gate_pass`]); a name not judged yet takes no slot.
fn keep_admitted(
    claims: Vec<super::hot_set::WatchClaim>,
    cache: &BTreeMap<String, WatchGate>,
) -> Vec<super::hot_set::WatchClaim> {
    claims
        .into_iter()
        .filter(|claim| {
            cache
                .get(&claim.instrument_id)
                .is_some_and(|gate| gate.admitted)
        })
        .collect()
}

/// What one tick's drain of common truth produced ([`Runner::drain_truth`]).
#[derive(Default)]
struct Drained {
    views: Vec<TruthView>,
    derived: usize,
    bar_refusals: usize,
    /// Wall time of [`Runner::drain_truth`]'s parts, ns: the composition's drains, the views'
    /// observation, the derivations, the publications of what they derived; then the rounds.
    spent_ns: [u128; 4],
    rounds: usize,
}

/// The reasons [`Runner::seed_today`] keeps for its `SHADOW_SEED_DONE` line; the count is whole.
const SEED_REASONS_KEPT: usize = 16;

/// Where [`Runner::seed_today`] stands (its `SHADOW_SEED_PROGRESS` / `SHADOW_SEED_DONE` lines).
#[derive(Default)]
struct SeedProgress {
    /// Inputs applied.
    inputs: u64,
    /// Rows of a tape the lanes are not built from, marked taken without being applied.
    taken: u64,
    /// Drains.
    drained: u64,
    /// Views the drains returned.
    views: u64,
    /// Facts common truth refused and derivations refused.
    refused: u64,
    /// The receipt instant reached.
    reached_at_ns: i64,
    apply_ns: u128,
    drain_ns: u128,
    /// [`Drained::spent_ns`] summed over the drains: common truth's drains, the views'
    /// observation, the derivations, the publications (DESK-1101 P3-4 — which part a seed spends).
    drain_parts_ns: [u128; 4],
    /// [`RuntimeComposition::sweep_counts`] when the line is written: full freshness walks, and
    /// new instants whose walk was skipped.
    sweeps: (u64, u64),
    /// Tails that could not be read at the boot, with why.
    unread: Vec<String>,
}

impl SeedProgress {
    /// One stderr line: the receipt instant reached as a share of `start` .. `boot_ns`, the
    /// counts and the spent milliseconds.
    fn note(
        &self,
        event: &str,
        start: i64,
        boot_ns: i64,
        started: std::time::Instant,
        refusals: &[String],
    ) {
        let span = boot_ns.saturating_sub(start);
        let reached_bp = if span > 0 {
            i128::from(self.reached_at_ns.saturating_sub(start).max(0)) * 10_000 / i128::from(span)
        } else {
            10_000
        };
        let ms = |ns: u128| ns / 1_000_000;
        eprintln!(
            "{}",
            serde_json::json!({
                "event": event,
                "inputs": self.inputs,
                "taken_unapplied": self.taken,
                "drained": self.drained,
                "views": self.views,
                "refused": self.refused,
                "refusals": refusals,
                "unread": self.unread,
                "reached_at_ns": self.reached_at_ns,
                "reached_bp": reached_bp,
                "elapsed_ms": started.elapsed().as_millis(),
                "apply_ms": ms(self.apply_ns),
                "drain_ms": ms(self.drain_ns),
                "drain_parts_ms": {
                    "truth_drain": ms(self.drain_parts_ns[0]),
                    "observe": ms(self.drain_parts_ns[1]),
                    "derive": ms(self.drain_parts_ns[2]),
                    "publish": ms(self.drain_parts_ns[3]),
                },
                "sweeps_full": self.sweeps.0,
                "sweeps_skipped": self.sweeps.1,
            })
        );
    }
}

/// The candidate records of the snapshot, by id.
fn committed_records(state: &RunnerState) -> BTreeMap<String, CandidateRecordWire> {
    state
        .candidates
        .iter()
        .map(|stored| (stored.record.id.as_str().to_owned(), stored.record.clone()))
        .collect()
}

/// The records of `registry` that differ from their `committed` row, in id order, each with its
/// row version (`Runner::rows`): `registry.records()` filtered on `committed` — without the wire
/// form of a closed record already found equal to its row (`settled`).
///
/// A closed record never changes: every move of the registry goes through an open record
/// (`open_record` refuses a closed one) and a discovery adds a record under a new id, so a
/// closed record equal to its committed row stays equal until the registry or `committed` is
/// read again, which empties `settled` (`Runner::resync`). A record the commit then writes was
/// not settled (it differed), so the commit never moves a settled row either. 2026-11-01:
/// 42,480 of 45,683 records closed, and restating every one each tick was `tick.commit.rows`
/// ~130 ms of a ~570 ms tick with every market closed (DESK-1101 P3-4).
fn changed_candidates(
    registry: &CandidateRegistry,
    committed: &BTreeMap<String, CandidateRecordWire>,
    versions: &BTreeMap<String, u64>,
    settled: &mut HashSet<String>,
) -> Vec<CandidateCommit> {
    let mut changed = Vec::new();
    for record in registry.iter() {
        let id = record.id().as_str();
        if settled.contains(id) {
            continue;
        }
        let wire = record.to_wire();
        if committed.get(id) == Some(&wire) {
            if !record.is_open() {
                settled.insert(id.to_owned());
            }
            continue;
        }
        changed.push(CandidateCommit {
            expected_row_version: versions.get(id).copied(),
            record: wire,
        });
    }
    changed
}

/// The candidate rows' versions, by id.
fn candidate_versions(state: &RunnerState) -> BTreeMap<String, u64> {
    state
        .candidates
        .iter()
        .map(|stored| (stored.record.id.as_str().to_owned(), stored.row_version))
        .collect()
}

/// The position rows' versions, by position id.
fn position_versions(state: &RunnerState) -> BTreeMap<String, u64> {
    state
        .positions
        .iter()
        .map(|stored| (stored.position_id.clone(), stored.row_version))
        .collect()
}

/// The held lots' `judge_view` rows as stored (generation 26), by position id: what the runner's
/// next commit compares with ([`Runner::judge_view_changes`]). Only lots: the scan's and the
/// planner's entities are theirs to state.
fn judge_views_of(state: &RunnerState) -> BTreeMap<String, Vec<JudgeViewRow>> {
    let mut views: BTreeMap<String, Vec<JudgeViewRow>> = BTreeMap::new();
    for row in &state.judge_view {
        if row.entity_kind == JudgeEntityKind::Lot {
            views
                .entry(row.entity_id.clone())
                .or_default()
                .push(row.clone());
        }
    }
    views
}

fn families_of(state: &RunnerState) -> BTreeMap<String, FamilyFact> {
    state
        .families
        .iter()
        .map(|fact| (fact.instrument.as_str().to_owned(), fact.clone()))
        .collect()
}

fn restore_scan(
    active: &ActiveSet,
    capabilities: &CapabilityRegistry,
    state: &RunnerState,
) -> Result<ScanRuntime> {
    ScanRuntime::restore(
        active,
        capabilities,
        ScanSnapshot {
            records: state
                .candidates
                .iter()
                .map(|stored| stored.record.clone())
                .collect(),
            issued_seq: state.issued_seq,
            families: state.families.clone(),
        },
    )
    .map_err(|error| composition(format!("scan restore: {}: {error}", error.code())))
}

/// Management as `state` holds it, its decisions' traces seeded from the `judge_view` rows last
/// committed (a restarted runner states what was stated until its machines decide again).
///
/// Only the lots of `accounts` — the accounts this runner plans: a lot of an account the
/// deployment no longer declares (the Shadow accounts, owner 2026-10-21) stays in its rows and is
/// never managed again; its candidate is retired at boot ([`Runner::retire_orphans`]). Every
/// package the set loads manages ([`ActiveSet::loaded`]): a lot entered under a version the set
/// holds `NO_NEW` beside its strategy's member keeps that version's rules (FIX-1025 C6(c)).
fn restore_manage(
    active: &ActiveSet,
    state: &RunnerState,
    accounts: &BTreeSet<String>,
) -> Result<ManageRuntime> {
    let mut manage = ManageRuntime::restore(
        active.loaded().map(|member| &member.verified),
        ManageSnapshot {
            issued_seq: state.issued_seq,
            lots: state
                .positions
                .iter()
                .filter(|stored| accounts.contains(&stored.account_id))
                .map(|stored| LotSnapshot {
                    position_id: stored.position_id.clone(),
                    account_id: stored.account_id.clone(),
                    lot_id: stored.lot_id.clone(),
                    state: stored.state.clone(),
                    sidecar: stored.sidecar.clone(),
                    applied_cursor: stored.applied_cursor,
                })
                .collect(),
        },
    )
    .map_err(|error| composition(format!("manage restore: {}: {error}", error.code())))?;
    manage.seed_traces(&state.judge_view);
    Ok(manage)
}

/// The bar store's floors the derived facts of a deployment read (`derive.rs`
/// `Derivation::new` refuses a store under them) — capacities, never warmups:
/// `STRUCTURE.SETUPS`, `STRUCTURE.CONFLUENCE` (the 52-week high), the regime and
/// the breadth read the lake scan's whole window
/// ([`super::derive::SETUPS_WINDOW`] `D1` bars, `plan/impl/STR-31-setups.md` §1
/// v1.3); `STRUCTURE.CONFLUENCE` and `STRUCTURE.ZONES` read the weekly swings
/// (`WEEKLY_MIN_WEEKS` `W1` bars). A lane is judged from the packages' own warmups
/// — the setup packages' `OHLCV.D1` 60 (the setups kernel's `JUDGE_MIN_BARS`) and
/// `OHLCV.W1` 12, lead 6e 2026-10-14: a new listing or a fresh mover is scanned
/// from 60 sessions — while the store keeps the windows; a shorter lane's weekly
/// levels, 52-week high and long rows are then absent with their cause, never a
/// block.
pub fn derived_lane_floors(facts: &[&str]) -> Vec<(Timeframe, usize)> {
    let reads = |any: &[&str]| any.iter().any(|fact| facts.contains(fact));
    let mut floors = Vec::new();
    if reads(&[
        super::derive::SETUPS,
        super::derive::CONFLUENCE,
        super::derive_regime::REGIME,
        super::derive_regime::BREADTH,
    ]) {
        floors.push((Timeframe::D1, super::derive::SETUPS_WINDOW));
    }
    if reads(&[super::derive::CONFLUENCE, super::derive::ZONES]) {
        floors.push((
            Timeframe::W1,
            stock_data::structure::key_levels::WEEKLY_MIN_WEEKS,
        ));
    }
    floors
}

/// The deepest `warmup_bars` the loaded packages — held versions too — declare per bar
/// timeframe.
pub(crate) fn lane_depths(active: &ActiveSet) -> Vec<(Timeframe, usize)> {
    let mut depths: BTreeMap<&'static str, (Timeframe, usize)> = BTreeMap::new();
    for member in active.loaded() {
        let contract = &member.verified.compiled.frozen.ir.data_contract;
        for requirement in contract.required.iter().chain(&contract.optional) {
            let Some(timeframe) = bar_timeframe(&requirement.capability) else {
                continue;
            };
            let depth = usize::try_from(requirement.warmup_bars.max(1)).unwrap_or(usize::MAX);
            let entry = depths.entry(timeframe.code()).or_insert((timeframe, depth));
            entry.1 = entry.1.max(depth);
        }
    }
    depths.into_values().collect()
}

/// Completed intraday bars a `SWING_PM_V4` lot's stage-1 structure reads
/// (`STRATEGY.md` §7-1, `manage.rs` `ladder_facts`): about ten sessions of `H1`,
/// enough for a confirmed low after the entry until the daily stage owns the
/// stop. `[U]` prior. A capacity, not a warmup: readiness is unchanged.
const LADDER_INTRADAY_BARS: usize = 70;

/// The intraday lanes the loaded `SWING_PM_V4` packages — a held version's lots too — read,
/// at [`LADDER_INTRADAY_BARS`].
fn ladder_lane_depths(active: &ActiveSet) -> Vec<(Timeframe, usize)> {
    active
        .loaded()
        .filter_map(|member| {
            match stock_strategy::position_policy_params(&member.verified.compiled.frozen.ir) {
                Ok(stock_strategy::policy_params::PositionPolicyParams::Ladder(ladder)) => {
                    Some((ladder.intraday_tf(), LADDER_INTRADAY_BARS))
                }
                _ => None,
            }
        })
        .collect()
}

/// The sessions a setup scenario waits for its entry: its queue TTL ends on
/// the 5th trading day after it is ready (`queue_ttl_5_trading_days`), plus
/// the session `ready_at` falls in. `setup_x_broken`'s "a trigger-TF low ≤ H
/// since `ready_at`" and T5's "a trigger-TF high ≥ E since `ready_at`"
/// (`plan/impl/STR-31-setups.md` §4) read every completed trigger bar from
/// `ready_at` on — a lane shorter than the wait reads `None`, `MISSING`, and
/// the guard holds the entry.
const SETUP_WAIT_SESSIONS: u64 = 6;

/// The longest regular session of the markets traded (KRX 09:00–15:30, the
/// US 09:30–16:00): 390 minutes.
const REGULAR_SESSION_NS: u64 = 390 * 60 * 1_000_000_000;

/// [`Runner`]'s `rs_member_returns`: a member's window return by member, window start and end,
/// and the price basis' generation.
type RsMemberReturns = BTreeMap<(String, i64, i64, u64), Option<f64>>;

/// The lanes the active setup packages (they require `STRUCTURE.SETUPS`)
/// judge "since `ready_at`" on, deep enough for their wait (contract v1.5):
/// the `M15` lane of completed bars, [`SETUP_WAIT_SESSIONS`] regular sessions
/// (156 bars) — every setup package's, S08's included (it declares
/// `OHLCV.M15` beside its `M1` trigger); and a trigger lane of another
/// timeframe the same depth, except `M1`, which holds the current session
/// only (390 bars: T1's opening window and today's part of the wait — six
/// sessions of `M1` over the universe would be ≈ 2 GB). Capacities, not
/// warmups: readiness is unchanged (lead 97 2026-10-11, on WP-A's finding).
fn setup_trigger_depths(active: &ActiveSet) -> Vec<(Timeframe, usize)> {
    let regular = |timeframe: Timeframe, sessions: u64| -> Option<(Timeframe, usize)> {
        let width = u64::try_from(super::interval_ns(timeframe)?).ok()?;
        let per_session = REGULAR_SESSION_NS.div_ceil(width);
        let depth = usize::try_from(per_session.checked_mul(sessions)?).ok()?;
        Some((timeframe, depth))
    };
    let mut depths = Vec::new();
    for member in active.members.values() {
        let ir = &member.verified.compiled.frozen.ir;
        // The intraday momentum rule reads the session's M1 from the open and
        // the previous session's for its M3 ATR (`discovery.rs`).
        if ir
            .discovery
            .policy_ref
            .as_ref()
            .and_then(DiscoveryRule::of)
            .is_some_and(|rule| rule.kind() == DiscoveryKind::IntradayMomentum)
        {
            depths.extend(regular(Timeframe::M1, 2));
        }
        let contract = &ir.data_contract;
        let setups = contract
            .required
            .iter()
            .chain(&contract.optional)
            .any(|requirement| requirement.capability.0 == super::derive::SETUPS);
        if !setups {
            continue;
        }
        depths.extend(regular(Timeframe::M15, SETUP_WAIT_SESSIONS));
        // The lattice's trigger lane, and STR-32 WP2's price and confirmation
        // lanes (`entry.price_tf`, `entry.confirm_tf`) the same way: `M1` the
        // current session only, any other the wait's sessions.
        let lanes = [
            Some(ir.entry.trigger_tf),
            ir.entry.price_tf,
            ir.entry.confirm_tf,
        ];
        for timeframe in lanes.into_iter().flatten() {
            if timeframe == Timeframe::M15 {
                continue;
            }
            let sessions = if timeframe == Timeframe::M1 {
                1
            } else {
                SETUP_WAIT_SESSIONS
            };
            depths.extend(regular(timeframe, sessions));
        }
    }
    depths
}

/// The `D1` depth the S04 grade reads (`derive_grade::daily_depth`), the
/// deepest of the accounts' markets, when S04 is active.
fn grade_daily_depth(active: &ActiveSet, accounts: &[Account]) -> Option<usize> {
    if !active.members.contains_key(S04_STRATEGY_ID) {
        return None;
    }
    accounts
        .iter()
        .map(|account| account.key.market())
        .filter(|market| super::derive_grade::has_screener_layer(*market))
        .map(super::derive_grade::daily_depth)
        .max()
}

/// Per market: `OHLCV.S1` where the boot binds it — the print a market event
/// is aged by — and `OHLCV.M1` where a minute tail follows the market (its
/// tape; SB-47: a US `M1` rolled from the prints re-ages nothing), else the
/// trigger timeframes of the active packages.
fn critical_capabilities(
    boot: &BootInputs,
    active: &ActiveSet,
    accounts: &[Account],
    tails: &[TailFeed],
) -> BTreeMap<&'static str, BTreeSet<CapabilityId>> {
    let triggers: BTreeSet<CapabilityId> = active
        .members
        .values()
        .map(|member| {
            CapabilityId(format!(
                "OHLCV.{}",
                member.verified.compiled.frozen.ir.entry.trigger_tf.code()
            ))
        })
        .collect();
    let mut critical = BTreeMap::new();
    for account in accounts {
        let market = account.key.market();
        let binds = |capability: &str| {
            boot.config()
                .bindings
                .iter()
                .any(|binding| binding.market == market && binding.capability == capability)
        };
        // With a minute tape an instrument the socket does not carry has no
        // print: its minute bars are its market events. One the socket
        // carries has both, and the older of the two ages it.
        let mut events = BTreeSet::new();
        if binds(PRINTS) {
            events.insert(CapabilityId(PRINTS.to_owned()));
            let minute_tape = tails
                .iter()
                .any(|tail| tail.market == market && tail.timeframe == Timeframe::M1);
            if binds(MINUTES) && minute_tape {
                events.insert(CapabilityId(MINUTES.to_owned()));
            }
        }
        critical.insert(
            market.code(),
            if events.is_empty() {
                triggers.clone()
            } else {
                events
            },
        );
    }
    critical
}

/// Drains `truth` at `at` and observes every view into `bars`.
fn drain_into(truth: &mut RuntimeComposition, bars: &mut BarStore, at: i64) -> Result<()> {
    let views = truth
        .drain(Time {
            monotonic_ns: at,
            unix_ns: at,
        })
        .map_err(composition)?;
    for view in &views {
        // The store's verdicts are the store's: a history bar it refuses is
        // one the live lane would refuse too.
        let _ = bars.observe(view);
    }
    Ok(())
}

/// How far below `HEALTHY` a quality is, for naming a window's worst bar:
/// a value nobody may assert (`CONFLICTED`) is the worst, then one not
/// delivered or not supplied, then a stale one, then a degraded one.
const fn quality_rank(quality: Quality) -> u8 {
    match quality {
        Quality::Healthy => 0,
        Quality::Degraded => 1,
        Quality::Stale => 2,
        Quality::Missing | Quality::Unsupported => 3,
        Quality::Conflicted => 4,
    }
}

/// Closes `market`'s session at `close_ns` in the scratch composition.
fn close_history(
    truth: &mut RuntimeComposition,
    bars: &mut BarStore,
    market: MarketId,
    close_ns: i64,
) -> Result<()> {
    truth
        .apply(
            RuntimeInput::SessionClose {
                market,
                session_close_ns: close_ns,
            },
            Time {
                monotonic_ns: close_ns,
                unix_ns: close_ns,
            },
        )
        .map_err(composition)?;
    drain_into(truth, bars, close_ns)
}

/// Replays past sessions' partitions through a scratch composition with the
/// same bar lanes and observes what it drains into `bars` — the store's
/// history, never common truth. Facts are applied in ingest order, each
/// distinct ingest instant drained on its own; each session is closed at its
/// completion before the first fact after it. Returns the generations read
/// per market.
fn warm_history(
    boot: BootInputs,
    lanes: Option<&LaneDeclaration>,
    root: &Path,
    feeds: &[LakeFeed],
    bars: &mut BarStore,
) -> Result<()> {
    let mut markets: BTreeSet<&'static str> = BTreeSet::new();
    let mut facts = Vec::new();
    for (ordinal, feed) in feeds.iter().enumerate() {
        let mut source = LakeReplaySource::open(
            root,
            &feed.partition,
            &feed.route,
            feed.provider.clone(),
            feed.ingest,
        )
        .map_err(composition)?;
        let mut index = 0_u64;
        while let Some(input) = source.next(FAR).map_err(composition)? {
            if let RuntimeInput::Fact { fact } = input {
                markets.insert(fact.market.code());
                facts.push((fact.ingested_at_ns, ordinal, index, fact));
            }
            index += 1;
        }
    }
    let (Some(first), Some(last)) = (
        facts.iter().map(|(at, ..)| *at).min(),
        facts.iter().map(|(at, ..)| *at).max(),
    ) else {
        return Ok(());
    };
    facts.sort_by_key(|(at, ordinal, index, _)| (*at, *ordinal, *index));
    // Every session each market completed inside the replayed span, in order.
    let mut closes = Vec::new();
    for code in &markets {
        let market = MarketId::from_code(code)?;
        let calendar = boot.calendar(market);
        let mut date = local_date(market, first);
        while date <= local_date(market, last) {
            if let Some(session) = session_on(calendar, date)? {
                closes.push((session.close_ns, market));
            }
            date = date
                .checked_add_days(Days::new(1))
                .ok_or_else(|| composition("history date overflows"))?;
        }
    }
    closes.sort_by_key(|(close, market)| (*close, market.code()));
    let mut closes: VecDeque<(i64, MarketId)> = closes.into_iter().collect();
    let mut truth = RuntimeComposition::new(
        boot,
        Time {
            monotonic_ns: first,
            unix_ns: first,
        },
    )
    .map_err(composition)?;
    if let Some(lanes) = lanes {
        truth = truth
            .with_bar_lanes_by_market(&lanes.timeframes, lanes.policy, &lanes.sources)
            .map_err(composition)?;
    }
    let mut clock = first;
    let mut facts = facts.into_iter().peekable();
    while let Some((at, _, _, fact)) = facts.next() {
        while let Some((close, market)) = closes.front().copied()
            && close <= at
        {
            closes.pop_front();
            if close >= clock {
                clock = close;
                close_history(&mut truth, bars, market, close)?;
            }
        }
        clock = clock.max(at);
        let now = Time {
            monotonic_ns: clock,
            unix_ns: clock,
        };
        let mut queue = VecDeque::from([fact]);
        while facts.peek().is_some_and(|(next, ..)| *next == at) {
            if let Some((_, _, _, fact)) = facts.next() {
                queue.push_back(fact);
            }
        }
        let mut drained = true;
        while let Some(fact) = queue.pop_front() {
            let returned = truth
                .apply(RuntimeInput::Fact { fact }, now)
                .map_err(composition)?;
            if returned.is_empty() {
                drained = false;
                continue;
            }
            // A full queue: drain it and offer the fact again, once.
            if drained {
                return Err(composition("a drained history queue refused a fact again"));
            }
            drain_into(&mut truth, bars, clock)?;
            drained = true;
            for fact in returned.into_iter().rev() {
                queue.push_front(fact);
            }
        }
        drain_into(&mut truth, bars, clock)?;
    }
    while let Some((close, market)) = closes.pop_front() {
        if close >= clock {
            clock = close;
            close_history(&mut truth, bars, market, close)?;
        }
    }
    Ok(())
}

/// The `candidate_grade` document of a SCENARIO valuation row: the report
/// (`stock_strategy::candidate_grade`) and the grade the §5-2 starter reads
/// from it (`starter_grade`, `null` = unknown).
/// The SCENARIO document's `candidate_grade` of a package with no grading rule (R1): the screen
/// it read and the screeners over it (`screen`, `screeners`, `candidate_types`, under the
/// report's `rule` and `rule_version`) — no grade, axis or source field: none is made up.
fn screen_document(report: &CandidateGradeReport) -> serde_json::Value {
    const KEPT: [&str; 5] = [
        "rule",
        "rule_version",
        "screen",
        "screeners",
        "candidate_types",
    ];
    match serde_json::to_value(report) {
        Ok(serde_json::Value::Object(map)) => serde_json::Value::Object(
            map.into_iter()
                .filter(|(key, _)| KEPT.contains(&key.as_str()))
                .collect(),
        ),
        _ => serde_json::Value::Null,
    }
}

fn grade_document(report: &CandidateGradeReport) -> serde_json::Value {
    let mut doc = serde_json::to_value(report).unwrap_or(serde_json::Value::Null);
    if let serde_json::Value::Object(map) = &mut doc {
        map.insert(
            "starter_grade".into(),
            serde_json::json!(report.starter_grade()),
        );
    }
    doc
}

/// The view's decided `HIDDEN_GEM.GRADE` (`derive_acc.rs`): the fact's grade
/// code when it is `HEALTHY` or `DEGRADED`; a `MISSING` fact carries none.
/// The currency an account of `market` keeps its money in.
const fn currency_of(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "KRW",
        MarketId::Us => "USD",
    }
}

fn decided_grade(view: &TruthView) -> Option<stock_strategy::accumulate::Grade> {
    use stock_strategy::accumulate::Grade;
    let fact = view.facts.get(&CapabilityId(
        super::derive_acc::HIDDEN_GEM_GRADE.to_string(),
    ))?;
    if !matches!(fact.quality, Quality::Healthy | Quality::Degraded) {
        return None;
    }
    match fact
        .codes
        .get(super::derive_acc::HIDDEN_GEM_GRADE_CODE)?
        .as_str()
    {
        "A" => Some(Grade::A),
        "B" => Some(Grade::B),
        "C" => Some(Grade::C),
        _ => None,
    }
}

/// G3 8th safety recheck MED 2 and 3 (lead 10-19): the most a frozen lot's sell may ask for —
/// the broker's holding of the pair less `others`, the pair's other open lots' ledgers (never
/// below zero) — from `stamp` only when it was observed since the freeze began (`frozen_at_ns`,
/// [`ManageMemory::contradicted_at_ns`]), is still valid at `now_ns`, states a holding and is not
/// being reconciled (`RECOVERING`: an execution event moved the pair since). Otherwise why the
/// ledger alone caps it. Shadow answers a pair every 5 s, each valid 15 s (`execution::driver`
/// `RECONCILE_INTERVAL_NS`, `RECONCILE_VALIDITY_NS`), and every execution event of the pair
/// sets it `RECOVERING` until the next answer.
///
/// [`ManageMemory::contradicted_at_ns`]: super::manage::ManageMemory::contradicted_at_ns
fn frozen_sell_ceiling(
    stamp: Option<&crate::execution::BrokerTruthStamp>,
    others: i64,
    frozen_at_ns: Option<i64>,
    now_ns: i64,
) -> std::result::Result<i64, String> {
    let Some(stamp) = stamp else {
        return Err("no broker answer for the pair".to_owned());
    };
    let Some(frozen_at) = frozen_at_ns else {
        return Err("the freeze's instant is not on record (frozen before it was kept)".to_owned());
    };
    if stamp.observed_at_ns < frozen_at {
        return Err(format!(
            "the broker's answer was observed at {}, before the freeze at {frozen_at}",
            stamp.observed_at_ns
        ));
    }
    if stamp.valid_until_ns < now_ns {
        return Err(format!(
            "the broker's answer lapsed at {} (now {now_ns})",
            stamp.valid_until_ns
        ));
    }
    if stamp.state == "RECOVERING" {
        return Err("the pair is being reconciled after an execution event".to_owned());
    }
    let Some(held) = stamp.position_qty else {
        return Err("the broker's answer states no whole-share holding".to_owned());
    };
    Ok(held.saturating_sub(others).max(0))
}

/// The broker's fees and tax of the day as the ledger takes them ([`Runner::broker_restatements`]
/// (c)): the answer's `fees_today`, unless it is 0 from a venue whose 0 states nothing
/// ([`stock_execution::BrokerVenue::states_zero_day_fees`]: KIS 모의투자 answers 금일제비용 0 once
/// it resets its day figures — KR-PAPER-1 2026-10-27 wrote 028670's six sell fills' 16,207 won of
/// fee-table fees to 0 from it). A positive figure is the broker's, whatever the venue; a live
/// venue's 0 is its statement. `None` = not stated: each fill keeps its own fee.
fn stated_day_fees(
    venue: Option<stock_execution::BrokerVenue>,
    fees: Option<Money>,
) -> Option<Money> {
    fees.filter(|fees| {
        fees.raw() != 0 || venue.is_some_and(stock_execution::BrokerVenue::states_zero_day_fees)
    })
}

mod basis_moved;
mod confirm;
mod entry_atr;
mod rank;
mod resting;
pub use basis_moved::SCENARIO_BASIS_MOVED;
pub use resting::{
    KR_BATCH_LEAD_NS, PLAN_PER_SECTOR, PreOpenDecision, PreOpenOutcome, PreOpenPhase,
    PreOpenPolicy, RESTING_PER_SECTOR, RESTING_REACH_ATR_MILLI, RestingPass, RestingPolicy,
    US_BATCH_LEAD_NS,
};

#[cfg(test)]
mod day_fees_gate {
    use stock_domain::numeric::Money;
    use stock_execution::BrokerVenue;

    use super::stated_day_fees;

    fn won(raw: i64) -> Option<Money> {
        Some(Money::new(raw, 0).unwrap())
    }

    /// KIS 모의투자's 0 (its day reset) states nothing; its positive figure, and a live venue's
    /// figure — 0 included — are the broker's; an answer without one states none.
    #[test]
    fn a_paper_zero_is_not_stated_and_a_live_zero_is() {
        let paper = Some(BrokerVenue::KisPaper);
        let live = Some(BrokerVenue::Toss);
        assert_eq!(stated_day_fees(paper, won(0)), None, "the paper reset");
        assert_eq!(stated_day_fees(paper, won(16_222)), won(16_222));
        assert_eq!(stated_day_fees(paper, None), None);
        assert_eq!(stated_day_fees(live, won(0)), won(0), "a live broker's 0");
        assert_eq!(stated_day_fees(live, won(1_019)), won(1_019));
        assert_eq!(stated_day_fees(live, None), None);
        assert!(!BrokerVenue::KisPaper.states_zero_day_fees());
        assert!(BrokerVenue::Toss.states_zero_day_fees());
    }
}

#[cfg(test)]
mod frozen_ceiling {
    use super::frozen_sell_ceiling;
    use crate::execution::BrokerTruthStamp;

    fn stamp(state: &str, observed: i64, valid: i64, qty: Option<i64>) -> BrokerTruthStamp {
        BrokerTruthStamp {
            state: state.to_owned(),
            observed_at_ns: observed,
            valid_until_ns: valid,
            position_qty: qty,
            market_value: None,
            position_cost: None,
        }
    }

    /// MED 2: the pair's other lots' shares are not the frozen lot's to sell.
    #[test]
    fn the_brokers_holding_less_the_other_lots_caps_a_frozen_lot() {
        let held = stamp("DIVERGED_UNKNOWN", 20, 40, Some(100));
        assert_eq!(frozen_sell_ceiling(Some(&held), 70, Some(10), 30), Ok(30));
        assert_eq!(frozen_sell_ceiling(Some(&held), 0, Some(10), 30), Ok(100));
        assert_eq!(frozen_sell_ceiling(Some(&held), 120, Some(10), 30), Ok(0));
    }

    /// MED 3: an answer from before the freeze, a lapsed one, one being reconciled, none, one
    /// without a holding, or a freeze whose instant is not kept caps nothing — the ledger alone.
    #[test]
    fn only_an_answer_since_the_freeze_and_still_valid_caps_a_frozen_lot() {
        let cases = [
            (
                Some(stamp("MATCHED", 5, 40, Some(60))),
                Some(10),
                "before the freeze",
            ),
            (Some(stamp("MATCHED", 20, 25, Some(60))), Some(10), "lapsed"),
            (
                Some(stamp("RECOVERING", 20, 40, Some(60))),
                Some(10),
                "reconciled",
            ),
            (
                Some(stamp("MATCHED", 20, 40, None)),
                Some(10),
                "no whole-share",
            ),
            (None, Some(10), "no broker answer"),
            (
                Some(stamp("MATCHED", 20, 40, Some(60))),
                None,
                "not on record",
            ),
        ];
        for (held, frozen_at, why) in cases {
            let refused =
                frozen_sell_ceiling(held.as_ref(), 0, frozen_at, 30).expect_err("the ledger alone");
            assert!(refused.contains(why), "{refused}");
        }
    }
}

#[cfg(test)]
mod intraday_seed_timing {
    use super::{INTRADAY_SEED_LEAD_NS, MINUTE_NS, intraday_seed_due};
    use chrono::NaiveDate;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    const OPEN: i64 = 1_000 * MINUTE_NS;

    #[test]
    fn the_boot_seeds_whatever_the_hour_once_per_date() {
        assert!(intraday_seed_due(None, day("2026-10-05"), true, None, 0));
        assert!(!intraday_seed_due(
            Some(day("2026-10-05")),
            day("2026-10-05"),
            true,
            None,
            0
        ));
    }

    #[test]
    fn a_tick_seeds_from_the_lead_before_the_open_of_a_new_date() {
        let yesterday = Some(day("2026-10-04"));
        let today = day("2026-10-05");
        let lead = OPEN - INTRADAY_SEED_LEAD_NS;
        assert!(!intraday_seed_due(
            yesterday,
            today,
            false,
            Some(OPEN),
            lead - 1
        ));
        assert!(intraday_seed_due(yesterday, today, false, Some(OPEN), lead));
        assert!(intraday_seed_due(
            yesterday,
            today,
            false,
            Some(OPEN),
            OPEN + 60 * MINUTE_NS
        ));
        assert!(!intraday_seed_due(
            Some(today),
            today,
            false,
            Some(OPEN),
            OPEN
        ));
    }

    #[test]
    fn a_closed_day_is_not_seeded_by_a_tick() {
        assert!(!intraday_seed_due(
            Some(day("2026-10-03")),
            day("2026-10-04"),
            false,
            None,
            OPEN
        ));
    }
}

#[cfg(test)]
mod universe_refresh {
    use super::pending_refresh;

    /// C1-4's marker: a diff pinning another shadow config is a pending refresh, never silent;
    /// the booted one is nothing to say; a file that is not a diff is said.
    #[test]
    fn a_universe_diff_pinning_another_config_is_a_pending_refresh() {
        let diff = br#"{"schema": "universe_diff.v1", "deployed_at": "2026-10-14T07:30:00+09:00",
            "shadow_config_sha256": "new", "added": [{}, {}], "removed": [{}]}"#;
        assert_eq!(pending_refresh(diff, "new"), Ok(None));
        let pending = pending_refresh(diff, "old")
            .expect("a diff")
            .expect("pending");
        assert!(
            pending.starts_with("deployed 2026-10-14T07:30:00+09:00 resolves +2 -1"),
            "{pending}"
        );
        assert!(pending_refresh(b"{}", "old").is_err());
        assert!(pending_refresh(b"not json", "old").is_err());
    }
}

#[cfg(test)]
mod watch_list_gate {
    use std::collections::BTreeMap;

    use chrono::NaiveDate;
    use stock_domain::market::MarketId;

    use super::super::hot_set::WatchClaim;
    use super::{WATCH_UNIVERSE_EXCLUDED, WatchGate, keep_admitted, watch_gate_pass};

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn claim(id: &str, market: MarketId, source: &'static str) -> WatchClaim {
        WatchClaim {
            market,
            instrument_id: id.to_owned(),
            distance_atr_milli: 0,
            source,
        }
    }

    fn wanted() -> BTreeMap<String, (MarketId, &'static str)> {
        [
            ("000010", MarketId::Kr, "D1_WATCH"),
            ("005930", MarketId::Kr, "D1_WATCH"),
            ("TINY", MarketId::Us, "RANK_SURGE"),
            ("AAPL", MarketId::Us, "RANK_SURGE"),
        ]
        .into_iter()
        .map(|(id, market, source)| (id.to_owned(), (market, source)))
        .collect()
    }

    /// The gates' verdicts: 000010 under the KR liquidity floor, TINY under the US one.
    fn verdict(id: &str) -> std::result::Result<(), (&'static str, String)> {
        match id {
            "000010" => Err(("BELOW_LIQUIDITY", "mean 3억 over 20 < 10억".to_owned())),
            "TINY" => Err(("BELOW_LIQUIDITY", "ADV20 2000000 < 10000000 USD".to_owned())),
            _ => Ok(()),
        }
    }

    fn admitted(cache: &BTreeMap<String, WatchGate>) -> Vec<String> {
        let claims = ["000010", "005930", "TINY", "AAPL", "NEW"]
            .into_iter()
            .map(|id| claim(id, MarketId::Kr, "D1_WATCH"))
            .collect();
        keep_admitted(claims, cache)
            .into_iter()
            .map(|claim| claim.instrument_id)
            .collect()
    }

    /// lead 08 2026-10-14: a name the §2 gate refuses (KR under the floor, US under its floor)
    /// takes no watch slot and is said once; an admitted one keeps its claim; one not judged yet
    /// has none; a new session judges again; a name no longer wanted, or whose market has no
    /// session, leaves the cache.
    #[test]
    fn a_refused_name_takes_no_watch_slot_and_is_said_once_per_session() {
        let mut cache = BTreeMap::new();
        assert!(admitted(&cache).is_empty(), "not judged yet: no slot");

        let mut judged = Vec::new();
        let refused = watch_gate_pass(
            &mut cache,
            wanted(),
            |_| Some(day("2026-10-14")),
            |id, _, _| {
                judged.push(id.to_owned());
                verdict(id)
            },
        );
        assert_eq!(judged.len(), 4);
        assert_eq!(admitted(&cache), ["005930", "AAPL"]);
        let said: Vec<(&str, &str, &str)> = refused
            .iter()
            .map(|r| (r.instrument.as_str(), r.strategy.as_str(), r.code))
            .collect();
        assert_eq!(
            said,
            [
                ("000010", "D1_WATCH", WATCH_UNIVERSE_EXCLUDED),
                ("TINY", "RANK_SURGE", WATCH_UNIVERSE_EXCLUDED)
            ]
        );
        assert!(refused[0].detail.starts_with("BELOW_LIQUIDITY:"));

        // The same session again: nothing judged, nothing said.
        let mut again = 0;
        let refused = watch_gate_pass(
            &mut cache,
            wanted(),
            |_| Some(day("2026-10-14")),
            |id, _, _| {
                again += 1;
                verdict(id)
            },
        );
        assert_eq!((again, refused.len()), (0, 0));
        assert_eq!(admitted(&cache), ["005930", "AAPL"]);

        // The next session: judged again; 000010 now over the floor.
        let mut next = Vec::new();
        let refused = watch_gate_pass(
            &mut cache,
            wanted(),
            |_| Some(day("2026-10-15")),
            |id, _, _| {
                next.push(id.to_owned());
                if id == "000010" { Ok(()) } else { verdict(id) }
            },
        );
        assert_eq!(next.len(), 4);
        assert_eq!(admitted(&cache), ["000010", "005930", "AAPL"]);
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].instrument, "TINY");

        // No longer wanted, or no session for its market: out of the cache.
        let mut fewer = wanted();
        fewer.remove("005930");
        let refused = watch_gate_pass(
            &mut cache,
            fewer,
            |market| (market == MarketId::Kr).then(|| day("2026-10-15")),
            |id, _, _| verdict(id),
        );
        assert!(refused.is_empty());
        assert_eq!(admitted(&cache), ["000010"]);
        assert!(!cache.contains_key("AAPL") && !cache.contains_key("005930"));
    }
}

#[cfg(test)]
mod daily_loss_value {
    use super::{capital_base, loss_base};
    use crate::composition::plan::MarkedHolding;
    use crate::execution::{CapitalView, KillView};
    use std::collections::{BTreeMap, BTreeSet};
    use stock_domain::market::MarketId;
    use stock_domain::numeric::{Money, Price};

    fn money(raw: i64) -> Money {
        Money::new(raw, 0).unwrap()
    }

    fn ledger(cash: i64, deployed: i64, journal: &[(&str, i64)]) -> CapitalView {
        CapitalView {
            account_id: "KR-PAPER-1".into(),
            market: MarketId::Kr,
            scale: 0,
            opening: money(100_000_000),
            cash_available: money(cash),
            hard_reserved: money(0),
            deployed: money(deployed),
            open_fee_basis: money(0),
            realized_pnl: money(0),
            deployed_by_instrument: journal
                .iter()
                .map(|(id, cost)| ((*id).to_owned(), money(*cost)))
                .collect(),
            pending_buy_by_instrument: BTreeMap::new(),
            account_revision: 1,
            kill: KillView::Absent,
            paused: false,
            clock_blocks_new_risk: false,
            draining: false,
            fresh_instruments: BTreeSet::new(),
            broker_truth: None,
            broker_equity: None,
            occupied_instruments: BTreeSet::new(),
            registered_intents: BTreeSet::new(),
            kill_scopes: BTreeSet::new(),
        }
    }

    fn marked(value: i64) -> MarkedHolding {
        MarkedHolding {
            value: money(value),
            mark: Price::new(1, 0).unwrap(),
            source: "TRADE",
            as_of_ns: 0,
        }
    }

    /// 2026-10-22 09:03:56: the ledger had booked 018880's and 096530's new partial fills
    /// (15 M) while the runner's lots still held the shares of the tick before. The planner's
    /// capital base read the account 15 % down for that tick; the loss value counts the new
    /// shares at cost and states only the marks' own P&L.
    #[test]
    fn a_fill_the_runner_has_not_taken_yet_counts_at_cost() {
        // A: 25 M at cost, marked 24.9 M, known to the runner. B: 15 M filled, journal behind.
        let view = ledger(60_000_000, 40_000_000, &[("A", 25_000_000)]);
        let marks = BTreeMap::from([("A".to_owned(), marked(24_900_000))]);
        let runner = BTreeMap::from([("A".to_owned(), 25_000_000_i128)]);
        assert_eq!(
            capital_base(&view, &marks).map(|m| m.raw()),
            Some(84_900_000)
        );
        assert_eq!(loss_base(&view, &marks, &runner), Some(99_900_000));
    }

    /// FIX-1025 A9: with the broker's own total stated (총평가금액 of a fresh balance), the
    /// capital base is that figure, whatever the ledger's cash and marks compose; without it,
    /// the composition as before.
    #[test]
    fn the_capital_base_is_the_brokers_total_when_it_states_one() {
        let mut view = ledger(60_000_000, 40_000_000, &[("A", 25_000_000)]);
        let marks = BTreeMap::from([("A".to_owned(), marked(24_900_000))]);
        assert_eq!(
            capital_base(&view, &marks).map(|m| m.raw()),
            Some(84_900_000)
        );
        view.broker_equity = Some(money(98_042_799));
        assert_eq!(
            capital_base(&view, &marks).map(|m| m.raw()),
            Some(98_042_799)
        );
        // Another scale than the account's is never taken.
        view.broker_equity = Some(Money::new(98_042_799, 2).unwrap());
        assert_eq!(
            capital_base(&view, &marks).map(|m| m.raw()),
            Some(84_900_000)
        );
    }

    /// The runner holds B's earlier 5 M at a 5.1 M mark while the ledger already has its 15 M:
    /// B's P&L is the runner's lots' own, the rest of its cost is counted at cost.
    #[test]
    fn a_partly_taken_fill_states_the_known_shares_pnl_only() {
        let view = ledger(
            60_000_000,
            40_000_000,
            &[("A", 25_000_000), ("B", 15_000_000)],
        );
        let marks = BTreeMap::from([
            ("A".to_owned(), marked(24_900_000)),
            ("B".to_owned(), marked(5_100_000)),
        ]);
        let runner = BTreeMap::from([
            ("A".to_owned(), 25_000_000_i128),
            ("B".to_owned(), 5_000_000),
        ]);
        assert_eq!(loss_base(&view, &marks, &runner), Some(100_000_000));
    }

    /// With every fill taken the loss value is the capital base: cash and the marks.
    #[test]
    fn with_nothing_in_flight_it_is_the_capital_base() {
        let view = ledger(
            60_000_000,
            40_000_000,
            &[("A", 25_000_000), ("B", 15_000_000)],
        );
        let marks = BTreeMap::from([
            ("A".to_owned(), marked(24_000_000)),
            ("B".to_owned(), marked(14_000_000)),
        ]);
        let runner = BTreeMap::from([
            ("A".to_owned(), 25_000_000_i128),
            ("B".to_owned(), 15_000_000),
        ]);
        assert_eq!(loss_base(&view, &marks, &runner), Some(98_000_000));
        assert_eq!(
            capital_base(&view, &marks).map(|m| i128::from(m.raw())),
            Some(98_000_000)
        );
    }

    /// A mark at another money scale states no value.
    #[test]
    fn a_mark_at_another_scale_states_nothing() {
        let view = ledger(60_000_000, 40_000_000, &[("A", 40_000_000)]);
        let mut odd = marked(1);
        odd.value = Money::new(1, 4).unwrap();
        let marks = BTreeMap::from([("A".to_owned(), odd)]);
        let runner = BTreeMap::from([("A".to_owned(), 40_000_000_i128)]);
        assert_eq!(loss_base(&view, &marks, &runner), None);
    }
}

#[cfg(test)]
mod changed_candidate_rows {
    //! `changed_candidates` (DESK-1101 P3-4) against the formula it replaced —
    //! `registry.records()` filtered on `committed` — over a registry that discovers, moves,
    //! closes and commits, and after the committed rows are read again.
    use std::collections::{BTreeMap, HashSet};

    use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
    use stock_domain::discovery::DiscoveryAxis;
    use stock_domain::instrument::InstrumentId;
    use stock_domain::scenario::Horizon;
    use stock_domain::time::Pit4;
    use stock_strategy::ir::RawIdentity;
    use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry, DiscoverySignal};

    use super::changed_candidates;
    use crate::execution::CandidateCommit;

    /// What the runner keeps of the committed rows (`Runner::committed`, its versions and
    /// `settled_candidates`).
    #[derive(Default)]
    struct Book {
        committed: BTreeMap<String, CandidateRecordWire>,
        versions: BTreeMap<String, u64>,
        settled: HashSet<String>,
    }

    impl Book {
        /// The rows the old `Runner::rows` restated.
        fn before(&self, registry: &CandidateRegistry) -> Vec<CandidateCommit> {
            registry
                .records()
                .into_iter()
                .filter(|record| self.committed.get(record.id.as_str()) != Some(record))
                .map(|record| CandidateCommit {
                    expected_row_version: self.versions.get(record.id.as_str()).copied(),
                    record,
                })
                .collect()
        }

        /// One tick's rows by both formulas, which must agree, then committed as
        /// `Runner::committed` takes them; how many there were.
        fn tick(&mut self, registry: &CandidateRegistry) -> usize {
            let old = self.before(registry);
            let new =
                changed_candidates(registry, &self.committed, &self.versions, &mut self.settled);
            assert_eq!(new, old);
            for row in &new {
                let id = row.record.id.as_str().to_owned();
                *self.versions.entry(id.clone()).or_insert(0) += 1;
                self.committed.insert(id, row.record.clone());
            }
            new.len()
        }
    }

    fn discover(registry: &mut CandidateRegistry, instrument: &str, at: i64) -> CandidateId {
        let signal = DiscoverySignal::new(
            InstrumentId::new(instrument).expect("instrument"),
            "base-1",
            Horizon::Days,
            Pit4::new(at, at, at, at).expect("pit"),
        )
        .expect("signal");
        let identity = RawIdentity {
            strategy_id: "W01".into(),
            version: "1.0.0".into(),
        };
        registry
            .discover(&signal, &identity, DiscoveryAxis::Structural)
            .expect("discovered")
            .candidate_id
    }

    #[test]
    fn the_settled_rows_are_the_rows_the_full_restatement_gave() {
        let mut registry = CandidateRegistry::new();
        let mut book = Book::default();

        let ids: Vec<CandidateId> = (1..=6)
            .map(|n| discover(&mut registry, &format!("KRX:00000{n}"), 100))
            .collect();
        assert_eq!(book.tick(&registry), 6);
        assert_eq!(book.tick(&registry), 0);
        assert!(book.settled.is_empty(), "nothing closed");

        // Moves and closes: the moved and the closed rows, then nothing.
        registry
            .advance(&ids[0], CandidateState::Observing, 200)
            .expect("observing");
        for id in &ids[1..4] {
            registry
                .close(id, CandidateTerminalReason::ThesisInvalidated, 300)
                .expect("closed");
        }
        assert_eq!(book.tick(&registry), 4);
        assert!(
            book.settled.is_empty(),
            "a written row settles a tick later"
        );
        assert_eq!(book.tick(&registry), 0);
        assert_eq!(book.settled.len(), 3, "the three closed rows");

        // A new epoch of a closed identity is a new record; a settled row stays out.
        let reopened = discover(&mut registry, "KRX:000002", 400);
        assert_ne!(reopened, ids[1]);
        registry
            .close(&ids[0], CandidateTerminalReason::ThesisInvalidated, 500)
            .expect("closed");
        assert_eq!(book.tick(&registry), 2);
        assert_eq!(book.tick(&registry), 0);
        assert_eq!(book.settled.len(), 4);

        // The committed rows read again (a resync): `settled` is emptied with them, and a closed
        // record whose row the read does not hold is restated.
        book.committed.remove(ids[2].as_str());
        book.settled.clear();
        assert_eq!(book.tick(&registry), 1);
        assert_eq!(book.tick(&registry), 0);
        assert_eq!(book.settled.len(), 4);
    }
}

#[cfg(test)]
mod unmapped_candidate_rows {
    //! O-29 (정민님 2026-11-04): the open candidates the boot retires because their instrument
    //! left every daily feed's universe — the 11-04 US four (IBOC · MLKN · RIGL · TCBI) — and
    //! the ones it leaves: a mapped instrument, a held lot, an entry in flight, a closed record.
    use std::collections::BTreeSet;

    use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
    use stock_domain::discovery::DiscoveryAxis;
    use stock_domain::entry::EntryState;
    use stock_domain::instrument::InstrumentId;
    use stock_domain::numeric::Price;
    use stock_domain::scenario::{
        Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
    };
    use stock_domain::time::Pit4;
    use stock_strategy::ir::RawIdentity;
    use stock_strategy::lifecycle::{CandidateRegistry, DiscoverySignal};

    use stock_domain::market::MarketId;

    use super::{every_market_fed, unmapped_candidates};

    fn discover(registry: &mut CandidateRegistry, instrument: &str) -> CandidateId {
        let signal = DiscoverySignal::new(
            InstrumentId::new(instrument).expect("instrument"),
            "base-1",
            Horizon::Days,
            Pit4::new(100, 100, 100, 100).expect("pit"),
        )
        .expect("signal");
        let identity = RawIdentity {
            strategy_id: "W01".into(),
            version: "1.0.0".into(),
        };
        registry
            .discover(&signal, &identity, DiscoveryAxis::Structural)
            .expect("discovered")
            .candidate_id
    }

    /// `id` observed and given a scenario: its entry machine starts at `WATCH`.
    fn ready(registry: &mut CandidateRegistry, id: &CandidateId) {
        registry
            .advance(id, CandidateState::Observing, 200)
            .expect("observing");
        let coordinates = ScenarioCoordinates::new(
            Price::new(1_000, 0).expect("price"),
            Some(Price::new(900, 0).expect("price")),
            None,
            "await".to_string(),
            10_000,
        )
        .expect("coordinates");
        let scenario = ScenarioEnvelope::new(
            format!("SCN:{}", id.as_str()),
            1,
            id.clone(),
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
        .expect("scenario");
        registry
            .attach_scenario(id, scenario, 300)
            .expect("scenario attached");
    }

    #[test]
    fn only_quiet_open_candidates_off_the_universe_are_retired() {
        let mut registry = CandidateRegistry::new();
        let observing = discover(&mut registry, "IBOC");
        let watching = discover(&mut registry, "MLKN");
        ready(&mut registry, &watching);
        let in_flight = discover(&mut registry, "RIGL");
        ready(&mut registry, &in_flight);
        registry
            .apply_entry_move(&in_flight, EntryState::Watch, EntryState::Armed, 400)
            .expect("armed");
        registry
            .apply_entry_move(&in_flight, EntryState::Armed, EntryState::Triggered, 500)
            .expect("triggered");
        let held = discover(&mut registry, "TCBI");
        let mapped = discover(&mut registry, "AAPL");
        let closed = discover(&mut registry, "XYZ");
        registry
            .close(&closed, CandidateTerminalReason::ThesisInvalidated, 600)
            .expect("closed");

        let universe = BTreeSet::from(["AAPL".to_owned(), "SPY".to_owned()]);
        let lots = BTreeSet::from([held.as_str().to_owned()]);
        let retired = unmapped_candidates(&registry, &universe, &lots);
        let mut expected = vec![(observing, false), (watching, true)];
        expected.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let mut got = retired.clone();
        got.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        assert_eq!(got, expected, "{retired:?}");
        assert!(
            !retired
                .iter()
                .any(|(id, _)| *id == mapped || *id == in_flight)
        );
    }

    /// A market the runner trades without a daily feed (or with an empty one) knows no universe:
    /// its candidates would all look unmapped, so nothing is retired.
    #[test]
    fn retirement_needs_every_traded_market_fed() {
        let both = [MarketId::Kr, MarketId::Us];
        assert!(every_market_fed(&both, &both));
        assert!(!every_market_fed(&both, &[MarketId::Kr]));
        assert!(every_market_fed(&[MarketId::Kr], &both));
        assert!(!every_market_fed(&[], &both));
    }

    #[test]
    fn an_armed_candidate_off_the_universe_is_retired_noted() {
        let mut registry = CandidateRegistry::new();
        let armed = discover(&mut registry, "IBOC");
        ready(&mut registry, &armed);
        registry
            .apply_entry_move(&armed, EntryState::Watch, EntryState::Armed, 400)
            .expect("armed");
        let universe = BTreeSet::from(["AAPL".to_owned()]);
        assert_eq!(
            unmapped_candidates(&registry, &universe, &BTreeSet::new()),
            vec![(armed, true)]
        );
    }
}

#[cfg(test)]
mod broker_reads_instant {
    //! OVERHAUL-1103 item 2: a broker read the tick received after its start is judged at a
    //! sample taken after it — its true age — and one still after that sample is out of clock
    //! order, never fresh and never "−N ms ago".
    use super::reads_instant;
    use crate::execution::BrokerReadStatus;
    use crate::service::Time;

    const NS: i64 = 1_000_000_000;

    fn time(unix_ns: i64) -> Time {
        Time {
            unix_ns,
            monotonic_ns: unix_ns,
        }
    }

    #[test]
    fn a_read_received_during_a_long_tick_is_judged_at_its_true_age() {
        // KR-PAPER-1 11-03 shape: a 46 s tick; the balance answered 23 s into it, the open
        // orders 20 s before it began; the freshness bound 30 s.
        let start = 1_000 * NS;
        let reads =
            BrokerReadStatus::new(Some(start + 23 * NS), Some(start - 20 * NS), true, 30 * NS);
        let why = reads
            .refusal_at(start)
            .expect("judged at the start: refused");
        assert!(
            why.contains("balance read received 23000 ms after the judging instant (clock order)")
                && why.contains("open orders read 20000 ms ago"),
            "{why}"
        );
        assert!(!why.contains("-"), "never a negative age: {why}");
        // The account read samples the clock after the inputs: 25 s into the tick.
        let at = reads_instant(time(start), time(start + 25 * NS));
        assert_eq!(at.unix_ns, start + 25 * NS);
        assert!(
            !reads.fresh_at(at.unix_ns),
            "the orders read is 45 s old: honestly stale"
        );
        let renewed =
            BrokerReadStatus::new(Some(start + 23 * NS), Some(start + 21 * NS), true, 30 * NS);
        assert!(
            renewed.fresh_at(at.unix_ns),
            "both read inside the tick: fresh"
        );
        assert_eq!(renewed.refusal_at(at.unix_ns), None);
    }

    #[test]
    fn a_clock_that_did_not_move_leaves_the_tick_instant() {
        let start = 1_000 * NS;
        assert_eq!(reads_instant(time(start), time(start)).unix_ns, start);
        assert_eq!(reads_instant(time(start), time(start - NS)).unix_ns, start);
    }
}

#[cfg(test)]
mod day_row_session_tests {
    use super::*;

    fn at(text: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(text)
            .expect("an instant")
            .timestamp_nanos_opt()
            .expect("in range")
    }

    /// A US read on a day with no session is the last completed session's: Friday's row is read
    /// on New York's Sunday, after Monday's KST batch.
    #[test]
    fn a_us_read_on_a_day_without_a_session_is_the_last_sessions() {
        let calendar =
            stock_data::calendar::UsRuleCalendar::new(std::collections::BTreeSet::new(), "test-us");
        let date = |text: &str| {
            day_row_session(&calendar, MarketId::Us, at(text)).map(|s| s.date.to_string())
        };
        // Saturday 07:50 KST = Friday 18:50 EDT: Friday's own date.
        assert_eq!(date("2026-10-30T22:50:15Z").as_deref(), Some("2026-10-30"));
        // Monday 07:50 KST = Sunday 17:50 EST: still Friday's.
        assert_eq!(date("2026-11-01T22:50:00Z").as_deref(), Some("2026-10-30"));
        // Tuesday 07:50 KST = Monday 17:50 EST: Monday's.
        assert_eq!(date("2026-11-02T22:50:00Z").as_deref(), Some("2026-11-02"));
    }
}
