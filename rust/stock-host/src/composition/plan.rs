//! Entry planning and capital arbitration (Shadow runner S-6): the step
//! between a triggered entry and the order the host reserves capital for.
//!
//! [`plan`] takes the tick's [`EntryIntentDraft`]s (the scan's triggers) and
//! returns what the tick commits for them: the [`ExecutionPlan`]s to reserve,
//! the candidate moves to apply, the `IMP-70` §15 rows of the refusals, the
//! one capital arbitration of the batch and its decision-tape links
//! (`WAVE2_CONTRACT` §0 step 5). It is pure — no clock, no I/O, no SQL, no
//! `HostService` (§4): the runner reads the account through
//! `HostService::capital_view` ([`PlanAccount::from_view`]), the market facts
//! off the tick's views, and hands the result to `HostService::commit_tick`.
//!
//! **A refusal never reaches the durable layer** (§3). Every condition under
//! which `commit_tick`, `reserve` or `ExecutionPlan::order` would refuse a plan
//! — the outbox bound included — is judged here first and becomes a row; a
//! plan is emitted only after `ExecutionPlan::order` accepted it. `commit_tick`
//! checks again, and a refusal there is a defect of this module.
//!
//! **One draft's refusal is that draft's.** A condition of a draft's own
//! package or data refuses that draft with a row and a release, and the rest
//! of the batch plans on: a `TRIGGERED` entry is never stepped again, so a
//! batch refused as a whole would leave every co-triggered candidate stuck.
//! [`PlanError`] is kept for breaks of the runner's contract (gate 0), which
//! no later tick can cure.
//!
//! # Inputs
//!
//! | input | what the planner reads |
//! |---|---|
//! | `drafts` | the scan's triggers of this tick, in any order |
//! | `candidates` | the scan's registry after the tick's views: each draft's record |
//! | `active` | the active set the scan runs: each package's hash, version and `capital_policy` |
//! | [`PlanAccount`] | one account's [`AccountSnapshot`] and every new-risk gate of `HostService::capital_view` |
//! | [`PlanMarket`] | per instrument: market, session, latest market event, quote, ADV, sector, Family |
//! | [`PlanPolicy`] | concentration limits, the venue's fee schedule and its preflight quote tolerance |
//! | `mode`, `at` | the execution mode the plans are handed off under; the decision instant |
//! | `frame_budget` | how many intents the execution outbox still takes this tick |
//! | `seq` | the runtime's single `engine_delivery_seq` cursor, after the scan (`IN-0021`) |
//!
//! # Gates
//!
//! Drafts are judged in the order of their `ENTRY_PM_INTENT` link's
//! [`OrderingKey`] — the arbitration order — and each draft stops at the
//! first gate that refuses it. Every refusal after gate 0 writes the draft's
//! row and releases its trigger.
//!
//! | # | gate | refuses with |
//! |---|---|---|
//! | 0 | the runner's contract: the mode may hand off; no draft's links lie past the cursor; the snapshot and the fee schedule are the account's; each draft's pin, scenario and entry link name one decision taken at `at`, under a package the active set holds at the pinned hash and version; one draft per candidate and per entry key; a positive quote tolerance | [`PlanError`] — the whole batch, nothing applied |
//! | – | the candidate's record is still the draft's trigger: open, `TRIGGERED` on the draft's scenario, not before its floor, before its expiry | [`SkippedDraft`] — no row, no move |
//! | 1 | the draft's intent is registered already | `MarkOrdered` only |
//! | 2 | account: kill `ENGAGED`/`UNREADABLE`, new risk paused, clock health, draining | `SAFETY_DENY` |
//! | 3 | package: a capital policy other than `RISK_BASED` or `TARGET_WEIGHT` (`UNSUPPORTED_CAPITAL_POLICY`), a risk budget with no rate (`UNSUPPORTED_RISK_BUDGET`), an accumulation plan other than [`ACCUMULATION_PLANS`] (`UNSUPPORTED_ACCUMULATION_PLAN`) | `SAFETY_DENY` |
//! | 3 | facts: none for the instrument (`MISSING`), another market's (`MARKET_MISMATCH`, `UNSUPPORTED`), scenario prices or ADV off the account's money scale (`SCALE_MISMATCH`, `UNSUPPORTED`), a negative ADV (`CONFLICTED`) | `DATA_NOT_READY` |
//! | 3 | instrument: session not `REGULAR` or unknown; broker truth not `MATCHED` and valid; held, with a working BUY, or sized earlier in the batch (arbitration may still refuse that one); no price stop (`RISK_BASED` only — ACCUMULATE has none, §7-2) | `SAFETY_DENY` |
//! | 3 | A11 공시 하드블록 (`disclosure.rs`, every package — `STRATEGY.md` §5-1 applies the HARD_GATE to ACCUMULATE too): a block-grade DART filing in the 90 days before the decision date (`DISCLOSURE_BLOCK`) | `SAFETY_DENY` |
//! | 3 | A11's input cannot show the window clear — no admissible snapshot, the instrument unlisted, the feed short (`DISCLOSURE_UNKNOWN`; a market without the rule, US, passes) | `DATA_NOT_READY` |
//! | 3 | market event unseen, from the future, or ≥ 15 min old | `DATA_NOT_READY` |
//! | 3 | quote absent, from the future, older than the policy's quote tolerance (`STALE`), or not `HEALTHY` — except a replay without a quote, which records `spread_unobserved` and passes | `DATA_NOT_READY` |
//! | 4 | the chase limit cannot be placed; the limit is not above the stop; the stop is wider than 8 % of the limit (`STOP_TOO_WIDE`); reward/risk below 1.5 (`HARD_GATE`) | `SAFETY_DENY` |
//! | 4 | the 1R budget sizes below one share | `CAPITAL_DENY` (policy) |
//! | 5 | spread above 50 bp of the mid; ADV 1 % leaves below one share | `LIQUIDITY_DENY` |
//! | 5 | the notional cap leaves below one share | `CAPITAL_DENY` (policy) |
//! | 4T | `TARGET_WEIGHT`: no decided `HIDDEN_GEM.GRADE` | `DATA_NOT_READY` |
//! | 4T | `TARGET_WEIGHT`: the limit cannot be placed; grade `C`; the tranche sizes below one share (`CAPITAL_DENY`), ADV 1 % leaves below one share (`LIQUIDITY_DENY`), the 10 % name cap or the 40 % sum of names above 5 % leaves none (`CAPITAL_DENY`) — see "ACCUMULATE sizing" | as named |
//! | 4T | `TARGET_WEIGHT` sized: `ACCUMULATE_UNMANAGED` — no ACCUMULATE lot management exists yet, so the sized tranche is stated and not ordered | `SAFETY_DENY` |
//! | 6 | the outbox's frame budget is used by the batch's earlier grants (`OUTBOX_BACKPRESSURE`) | `SAFETY_DENY` |
//! | 6 | the batch's arbitration refuses the request | `CAPITAL_DENY` (capital), with `COMPETING_OPPORTUNITY` when the request alone would have been granted |
//! | 7 | `ExecutionPlan::order` refuses the plan | [`PlanError::Internal`] — a defect |
//!
//! `WAVE2_CONTRACT` §6's sizing chain names `CAPITAL_DENY` for every size below
//! one share; a size the ADV clip leaves below one share is refused
//! `LIQUIDITY_DENY` here instead — the more precise §15 reason, since the cash
//! was there and the market's depth was not.
//!
//! # Sizing
//!
//! Every figure is an integer at the account's money scale, which the gates
//! hold equal to the price scale (`reserve` compares them); the only division
//! is a floor, or a ceiling for the fee budget.
//!
//! ```text
//! limit       = tick_floor(entry × (10_000 + chase_bp) / 10_000)      buy limit, never above the cap
//! risk        = limit − stop                                          worst fill ⇒ loss ≤ 1R
//! width       = risk / limit                                          above 8 % refuses
//! final_mult  = clamp(rr_mult × grade × vol × regime × overheat, 0.25, 2.0)
//! qty         = floor(capital_base × risk_bp × final_mult / (10_000 × risk))
//! qty         = min(qty, floor(floor(ADV × 1 %) / limit))              ADV absent: not clipped, stamped
//! qty         = min(qty, floor(floor(capital_base × 20 %) / limit))    notional cap
//! fee_budget  = ceil(qty × limit × commission_rate) + (qty − 1)       every split of the order covered
//! requested   = qty × limit + fee_budget                              what `reserve` locks
//! ```
//!
//! `capital_base` is [`AccountSnapshot::capital_base`]. The chase cap follows
//! the instrument's Family ([`chase_archetype`]); the grade, volatility,
//! regime and overheat axes have no producer yet and are neutral, so only
//! `rr_mult` moves: `(target − limit) / risk` below 1.5 refuses, below 3.0 is
//! ×0.5, else ×1.0, no target ×1.0. The 20 % cap is the policy's
//! `per_instrument_ppm` — the same number arbitration holds the request to.
//!
//! The fee budget covers the venue's rounding. The shadow venue charges each
//! fill its fee rounded up to the account's minor unit, and an order of `qty`
//! shares at or below its limit fills in at most `qty` fills, so it costs at
//! most `ceil(X) + qty − 1` where `X` is the exact fee of the whole order at
//! the limit: `n` fills round up by less than one unit each, and the sum of
//! their rounded fees is an integer below `X + n`.
//!
//! | constant | value | source |
//! |---|---|---|
//! | risk budget | `NAV_RISK_0P5PCT_V1` = 50 bp | [`RISK_BUDGETS`]; `STRATEGY.md` §6 1R = 0.5 % NAV |
//! | chase cap | breakout 300 bp · recovery 150 bp · pullback 100 bp | [`ChaseArchetype`]; `STRATEGY.md` §4 추격 금지 |
//! | stop width | 8 % of the limit | [`MAX_STOP_WIDTH_BP`]; `STRATEGY.md` §6 stop 폭 상한 SWING 8 % (`STOP_TOO_WIDE`) |
//! | reward/risk | floor 1.5 · full 3.0 · between ×0.5 | `STRATEGY.md` §5-1 `RR_TOO_LOW` → multiplier |
//! | multiplier clamp | 0.25 … 2.0 | `STRATEGY.md` §5-3 |
//! | participation | 1 % of ADV | `STRATEGY.md` §6 참여율 |
//! | spread | 50 bp of the mid | `WAVE2_CONTRACT` §6; mid basis = `stock_provider::quote::SPREAD_BASIS` |
//! | stale market | ≥ 15 min | `stock_execution::ENTRY_BLOCK_TIER_NS`; `STRATEGY.md` §8 |
//! | stale quote | above [`PlanPolicy::quote_max_age_ns`] | the venue's preflight check 13 (`StaleThresholds::quote_ns`) |
//! | notional cap | 20 % of capital (`per_instrument_ppm` 200 000) | `STRATEGY.md` §6 |
//! | sector · pending | 1 000 000 ppm (non-binding) | `STRATEGY.md` §6 경고선 |
//!
//! # ACCUMULATE sizing (`TARGET_WEIGHT`, `STRATEGY.md` §7-2)
//!
//! 대표님 확정 2026-09-27: the planner sizes an ACCUMULATE package's **first**
//! tranche — the entry the package's guard triggers only when every ACC gate
//! passes — with the kernel's §7-2 chain
//! (`stock_strategy::accumulate::tranche::size_tranche`), per account:
//!
//! ```text
//! limit      = tick_floor(entry)                                  no chase: ACCUMULATE buys at or under its entry
//! target     = capital_base × target_weight_bps / 10 000
//! scheduled  = floor(target / 12)
//! mult       = clamp(grade × regime, 0.25, 2.0)                   A 1.5 · B 1.0 · C refused; regime 1.0 (no producer)
//! qty        = floor(floor(scheduled × mult) / limit)
//! qty        ≤ floor(ADV × 1 % / limit) · 10 % of capital per name · names above 5 % ≤ 40 %
//! ```
//!
//! The spread gate is the same as `RISK_BASED`'s. Later tranches (one per
//! trading week, `ACCUMULATION.TRANCHE_DUE`) add to a held position, which
//! gate 3 refuses — they need the ACCUMULATE lot management that does not
//! exist yet: `manage.rs` refuses to open an ACCUMULATE lot. So a sized
//! tranche is **refused** `SAFETY_DENY` `ACCUMULATE_UNMANAGED`, its row
//! stating the sized numbers; no plan, no reservation, no order. Granting it
//! would reserve capital for a lot the tick then cannot open.
//!
//! # Arbitration
//!
//! Every sized request enters one [`arbitrate`] call on the account's one
//! snapshot, ordered by its entry link's key (`IN-0035`, `IMP-70` §8). The
//! grants are then held to `frame_budget`: once that many requests are
//! granted, every later request — granted or not — is refused
//! `OUTBOX_BACKPRESSURE` before arbitration, and the batch is arbitrated again
//! without them, so the allocation states exactly the requests that can reach
//! the venue. Arbitration decides in key order, so the requests before the cut
//! are decided as they were.
//!
//! A refused request is arbitrated again alone on the same snapshot: granted
//! alone, it lost to the batch, and its row reads `[CAPITAL_DENY,
//! COMPETING_OPPORTUNITY]` naming the candidate of the latest earlier grant
//! on the axis that refused it (any grant for cash and pending exposure, the
//! same instrument or sector for those); refused alone, it is `CAPITAL_DENY`.
//! Both carry the arbitration's precise denial as their [`CapitalDenial`].
//!
//! # Plans
//!
//! One `LIMIT` `BUY` per granted request, in arbitration order:
//!
//! | field | value |
//! |---|---|
//! | intent | [`entry_intent_id`], lot [`entry_lot_id`], the draft's pin, `SHADOW` book, `AUTO` actor |
//! | `intent_revision` | 1 |
//! | `expected_account_revision` | the snapshot's revision — every plan of the batch: `commit_tick` checks the batch against that one revision and applies the plans in order |
//! | `expected_position_revision` | 0 — the instrument holds no position (gate 3) |
//! | `purpose`, `tif` | `ADD` (new risk), `DAY` |
//! | `reservation_price` | the limit |
//! | `fee_budget` | as sized |
//! | `decision` | the draft's prefix, unchanged |
//!
//! # Candidate moves and rows
//!
//! A granted draft gets [`CandidateDirective::MarkOrdered`]; a refused one
//! [`CandidateDirective::ReleaseTrigger`], its reason the row's last code, so
//! the entry returns to `WATCH` and triggers again on later data. Every
//! refused trigger writes its row: the kernel clears a candidate's why_not
//! marker when its entry triggers, so a trigger refused again on a later tick
//! is a new decision with a row of its own. Rows are decided at `at` under the
//! draft's package pin; their evidence is the read set the trigger decided on
//! (`read_set:<digest>` and its fact ids), then `account:<id>@<revision>`,
//! then, for an arbitration refusal, `allocation:<allocation_hash>`.
//! `data_quality` is the worst of what the planner read for the instrument —
//! market event age and, where one is required, the quote; `MISSING` without
//! facts — whatever gate refused, except that a `DATA_NOT_READY` row carries
//! the quality of the read that refused it.
//!
//! # Tape links
//!
//! Each arbitrated request adds a `CAPITAL_DECISION` link under its draft's
//! `ENTRY_PM_INTENT` link; a granted one adds an `ORDER_INTENT` link under
//! that. A request refused before arbitration adds none: its path ends at the
//! entry. `engine_delivery_seq` continues the caller's cursor, incremented
//! before each link, in arbitration order; `source_seq` and the semantic
//! fingerprint are the entry link's — one decision, one fingerprint; nothing
//! names `after`, and neither link is a root, so neither names market facts.
//!
//! | link | item id | `priority_class` | numbers |
//! |---|---|---|---|
//! | `CAPITAL_DECISION` | `capital:<candidate>@<at>` | `SCENARIO` → P2 | `qty` `limit` `requested` `granted` `budget_1r` `final_mult` · `adv_cap_qty` or `adv_absent` · `spread_unobserved` |
//! | `ORDER_INTENT` | the plan's intent id — the id `ExecutionPlan::order` submits under, by which `commit_tick` pairs the plan with its link | `EXECUTION` → P1 | `qty` `limit` `fee_budget` |
//!
//! The allocation commits as `allocation:<input_digest>`, decided at `at`: the
//! same inputs committed again are the same row.
//!
//! # What the runner owes
//!
//! * `HostService::capital_view` and `HostService::commit_tick` at the same
//!   `Time`, with no intake between them: the snapshot's revision, cash and
//!   fresh-truth set are what `commit_tick` judges the plans against.
//! * One [`plan`] per account per tick: every plan of an account carries the
//!   one revision its batch was decided on.
//! * `frame_budget` = what the execution outbox still takes this tick after
//!   the manage step's frames (exits and cancels go first): the host's outbox
//!   bound less its unacknowledged frames less the frames the tick already
//!   sends.
//! * [`PlanPolicy::quote_max_age_ns`] = the quote tolerance the venue's
//!   preflight is configured with.
//! * The directives applied to the scan's registry, and the drafts' links,
//!   the batch's links, rows, allocation and plans committed in one tick.
//!
//! # Not decided here
//!
//! The starter-and-ladder split (`STRATEGY.md` §5-2) — one leg carries the
//! whole 1R; grade, volatility, regime and overheat multipliers until their
//! producers exist; ordering an ACCUMULATE tranche (sized, then refused
//! `ACCUMULATE_UNMANAGED`, above); applying the moves — the runner does, on
//! the scan's registry.

use std::collections::{BTreeMap, BTreeSet};

use stock_data::calendar::SessionState;
use stock_data::tick::round_to_market_tick;
use stock_domain::candidate::CandidateId;
use stock_domain::capital::{CapitalPolicy, CapitalRequest, CapitalRequestBody};
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::family::Family;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_domain::time::{OrderingKey, Pit4};
use stock_execution::{
    AccountKey, ENTRY_BLOCK_TIER_NS, FeeSchedule, IntentId, LotId, PreflightQuote, StrategyId,
    StrategyIntent, TimeInForce,
};
use stock_position::arbitration::{
    AccountId, AccountSnapshot, Allocation, ArbitrationRequest, ConcentrationLimits, DenialReason,
    PPM_DENOMINATOR, PositionExposure, RequestId, SectorId, arbitrate,
};
use stock_position::{Purpose, Side};
use stock_provider::orchestrator::health::worse_of;
use stock_runtime::event::EventPayloadKind;
use stock_runtime::no_trade::{
    CapitalDenial, Counterfactual, NoTradeReason, NoTradeRecord, NoTradeRecordDraft,
};
use stock_runtime::tape::{NumericObservation, StepItem, StepKind, TapeLink};
use stock_runtime::trial::PackagePin;
use stock_strategy::accumulate::Grade;
use stock_strategy::accumulate::tranche::{TRANCHES, TrancheSizing, size_tranche};
use stock_strategy::lifecycle::CandidateRegistry;
use stock_strategy::registry::store::ActiveSet;

use super::disclosure::DisclosureGate;
use super::scan::{EntryIntentDraft, read_set_refs};
use crate::execution::{AllocationCommit, CapitalView, ExecutionPlan, KillView};

// ── policy ───────────────────────────────────────────────────────────────────

/// Risk budgets a `RISK_BASED` package may reference, in basis points of the
/// capital base: `(risk_budget_policy_ref, bp)`.
///
/// `NAV_RISK_0P5PCT_V1` is registered in `stock_strategy::registry::policy`
/// as "per-name risk 1R = 0.5 % NAV" (`STRATEGY.md` §6). A reference not
/// listed here has no rate the planner could apply: the draft is refused
/// (`UNSUPPORTED_RISK_BUDGET`).
pub const RISK_BUDGETS: [(&str, u32); 1] = [("NAV_RISK_0P5PCT_V1", 50)];

/// Accumulation plans a `TARGET_WEIGHT` package may reference:
/// `EQUAL_12_TRANCHE_V1` (`stock_strategy::registry::policy`; §7-2 "회차 12 =
/// 목표액 / 12 균등", one per trading week — 대표님 확정 2026-09-27).
pub const ACCUMULATION_PLANS: [&str; 1] = ["EQUAL_12_TRANCHE_V1"];

/// `final_mult`, and each axis of it, in millionths.
const PPM: i128 = 1_000_000;

/// Basis points in one.
const BP: i128 = 10_000;

/// `rr_mult` between the floor and full size (`STRATEGY.md` §5-1: "RR
/// 1.5~3.0 구간 0.5×").
const RR_HALF_PPM: i128 = 500_000;

/// `final_mult`'s clamp (`STRATEGY.md` §5-3).
const MULT_MIN_PPM: i128 = 250_000;
const MULT_MAX_PPM: i128 = 2_000_000;

/// The widest stop, in basis points of the limit, a SWING entry is taken with
/// (`STRATEGY.md` §6 "stop 폭 상한 | SWING 8% … 넘으면 REJECT(STOP_TOO_WIDE)").
/// Exactly 8 % passes; one unit wider refuses.
pub const MAX_STOP_WIDTH_BP: u32 = 800;

/// The share of ADV one order may take (`STRATEGY.md` §6 참여율 1 %).
pub const ADV_PARTICIPATION_BP: u32 = 100;

/// The widest spread, against the mid, at which new risk is entered
/// (`WAVE2_CONTRACT` §6).
pub const MAX_SPREAD_BP: u32 = 50;

/// The notional cap of one position, in ppm of the capital base
/// (`STRATEGY.md` §6 "포지션 notional 캡 20% 계좌자본"). [`PlanPolicy::v1`]
/// hands it to arbitration as `per_instrument_ppm`; the sizing reads the
/// policy's value.
pub const NOTIONAL_CAP_PPM: u32 = 200_000;

/// The sector used for an instrument whose facts name none.
pub const UNCLASSIFIED_SECTOR: &str = "UNCLASSIFIED";

/// Tranches a request plans up front: one leg carries the whole 1R
/// (module doc, "Not decided here").
const PLANNED_TRANCHES: u8 = 1;

/// How far above its entry an order may chase, by the archetype of the
/// instrument's Family (`STRATEGY.md` §4 추격 금지: "BREAKOUT 3.0%·RECLAIM
/// 1.5%·PULLBACK 1.0%").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChaseArchetype {
    /// A new boundary taken.
    Breakout,
    /// Lost territory recovered.
    Recovery,
    /// Everything else — the tightest cap.
    Pullback,
}

impl ChaseArchetype {
    /// The cap in basis points of the entry.
    pub const fn cap_bp(self) -> u32 {
        match self {
            ChaseArchetype::Breakout => 300,
            ChaseArchetype::Recovery => 150,
            ChaseArchetype::Pullback => 100,
        }
    }

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ChaseArchetype::Breakout => "BREAKOUT",
            ChaseArchetype::Recovery => "RECOVERY",
            ChaseArchetype::Pullback => "PULLBACK",
        }
    }
}

/// The chase archetype of a Family (`STRATEGY.md` §3-5 플레이북 ↔ Family,
/// §3-2b 아키타입).
///
/// | Family | playbooks | archetype |
/// |---|---|---|
/// | `F02_BREAKOUT_CONTINUATION` | S04, S08 | breakout |
/// | `F08_RECLAIM_RECOVERY` | S10, S07 | recovery |
/// | `F01_TREND_CONTINUATION`, `F04_PULLBACK_CONTINUATION`, `F06_REVERSAL` | S06, S03s, S09 | pullback |
/// | `F03`, `F05`, `F07`, `UNRESOLVED`, none known | — | pullback |
///
/// A Family no playbook maps to chases least: the tightest cap never pays
/// more than a mapped one would, and the 1R bound holds at any cap.
pub const fn chase_archetype(family: Option<Family>) -> ChaseArchetype {
    match family {
        Some(Family::F02BreakoutContinuation) => ChaseArchetype::Breakout,
        Some(Family::F08ReclaimRecovery) => ChaseArchetype::Recovery,
        _ => ChaseArchetype::Pullback,
    }
}

/// The venue-facing half of the sizing policy; every other number is a
/// constant of this module (module doc, "Sizing").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanPolicy {
    /// Arbitration's ceilings. `per_instrument_ppm` is also the sizing's
    /// notional cap.
    pub limits: ConcentrationLimits,
    /// The venue's fee schedule: the fee budget is its `BUY` commission at the
    /// limit, so a fill never costs more than the reservation holds.
    pub fees: FeeSchedule,
    /// The oldest quote an entry is planned on, in ns: the tolerance the
    /// venue's preflight holds a non-protective order's quote to
    /// (`StaleThresholds::quote_ns`, check 13), so the planner never grants
    /// an order preflight refuses for its quote's age. Positive.
    pub quote_max_age_ns: i64,
}

impl PlanPolicy {
    /// The adopted policy: the notional cap as the instrument ceiling, the
    /// sector and pending-exposure ceilings non-binding (`STRATEGY.md` §6 —
    /// warning lines, not caps), fees and quote tolerance as the venue
    /// applies them. A non-positive tolerance is refused: preflight's own
    /// thresholds refuse one.
    pub fn v1(fees: FeeSchedule, quote_max_age_ns: i64) -> Result<PlanPolicy, PlanError> {
        if quote_max_age_ns <= 0 {
            return Err(PlanError::Policy(format!(
                "the quote tolerance must be positive, got {quote_max_age_ns}ns"
            )));
        }
        let limits = ConcentrationLimits::new(NOTIONAL_CAP_PPM, PPM_DENOMINATOR, PPM_DENOMINATOR)
            .map_err(internal)?;
        Ok(PlanPolicy {
            limits,
            fees,
            quote_max_age_ns,
        })
    }
}

// ── inputs ───────────────────────────────────────────────────────────────────

/// One account as the planner reads it: the arbitration snapshot and every
/// new-risk gate (`HostService::capital_view`).
///
/// The account's market is the key's, its money scale and revision the
/// snapshot's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanAccount {
    /// The account; its market is the batch's.
    pub account: AccountKey,
    /// The one picture arbitration runs against; its revision is every plan's
    /// `expected_account_revision`.
    pub snapshot: AccountSnapshot,
    /// Kill switch: absent = inactive, unreadable = active (`STRATEGY.md` §8).
    pub kill: KillView,
    /// New risk paused by a durable control.
    pub paused: bool,
    /// Clock health refuses new risk (OPS-17).
    pub clock_blocks_new_risk: bool,
    /// The host is draining.
    pub draining: bool,
    /// Instruments whose broker truth is `MATCHED` and valid now.
    pub fresh_instruments: BTreeSet<String>,
    /// Instruments held or with a working BUY.
    pub occupied_instruments: BTreeSet<String>,
    /// Every intent id registered for the account.
    pub registered_intents: BTreeSet<String>,
}

impl PlanAccount {
    /// The planner's account from the runtime's read seam.
    ///
    /// The snapshot is the partition `capital_view` states: free cash, the
    /// hard reservations as pending exposure, and the cost basis of each held
    /// instrument as its exposure, in the sector `market` names for it
    /// ([`UNCLASSIFIED_SECTOR`] when it names none).
    pub fn from_view(view: &CapitalView, market: &PlanMarket) -> Result<PlanAccount, PlanError> {
        let account_error = |error: String| PlanError::Account(error);
        let account = AccountKey::new(view.account_id.clone(), view.market)
            .map_err(|error| account_error(error.to_string()))?;
        let mut positions = Vec::with_capacity(view.deployed_by_instrument.len());
        for (instrument, notional) in &view.deployed_by_instrument {
            let id = InstrumentId::new(instrument.clone())
                .map_err(|error| account_error(error.to_string()))?;
            positions.push(
                PositionExposure::new(id, market.sector_of(instrument)?, *notional)
                    .map_err(|error| account_error(error.to_string()))?,
            );
        }
        let snapshot = AccountSnapshot::new(
            AccountId::new(view.account_id.clone())
                .map_err(|error| account_error(error.to_string()))?,
            view.account_revision,
            view.cash_available,
            view.hard_reserved,
            positions,
        )
        .map_err(|error| account_error(error.to_string()))?;
        if snapshot.scale() != view.scale {
            return Err(PlanError::Account(format!(
                "the view states scale {} and carries money at scale {}",
                view.scale,
                snapshot.scale()
            )));
        }
        Ok(PlanAccount {
            account,
            snapshot,
            kill: view.kill,
            paused: view.paused,
            clock_blocks_new_risk: view.clock_blocks_new_risk,
            draining: view.draining,
            fresh_instruments: view.fresh_instruments.clone(),
            occupied_instruments: view.occupied_instruments.clone(),
            registered_intents: view.registered_intents.clone(),
        })
    }

    /// Which gate of the account refuses new risk, if one does.
    fn block(&self) -> Option<String> {
        let kill = match self.kill {
            KillView::Engaged => Some("ENGAGED"),
            KillView::Unreadable => Some("UNREADABLE"),
            KillView::Absent | KillView::Clear => None,
        };
        if let Some(kill) = kill {
            return Some(format!(
                "kill switch {kill}: new risk is refused (STRATEGY.md §8)"
            ));
        }
        if self.paused {
            return Some("new risk is paused by a durable control".to_string());
        }
        if self.clock_blocks_new_risk {
            return Some("clock health refuses new risk (OPS-17)".to_string());
        }
        if self.draining {
            return Some("the host is draining: only protective exits are admitted".to_string());
        }
        None
    }
}

/// What the planner reads about one instrument at the decision instant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstrumentFacts {
    /// The instrument's market; must be the account's.
    pub market: MarketId,
    /// The calendar's session at the instant; `None` = the calendar has no
    /// verdict.
    pub session: Option<SessionState>,
    /// The latest execution-critical market event
    /// (`TruthView::execution_market_event_ns`); `None` = none observed.
    pub last_market_event_ns: Option<i64>,
    /// Top of book, when one is known.
    pub quote: Option<PreflightQuote>,
    /// Average daily traded value at the account's money scale, when known.
    pub adv_turnover: Option<Money>,
    /// Concentration bucket; `None` = [`UNCLASSIFIED_SECTOR`].
    pub sector: Option<SectorId>,
    /// The instrument's Family knowable at the instant; picks the chase cap.
    pub family: Option<Family>,
    /// The decided §3-2 grade (`HIDDEN_GEM.GRADE`) at the instant, when one
    /// is; sizes a `TARGET_WEIGHT` tranche.
    pub hidden_gem_grade: Option<Grade>,
    /// The A11 disclosure gate at the instant (`disclosure::entry_gate`).
    pub disclosure: DisclosureGate,
}

/// The tick's market facts, by instrument id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanMarket {
    /// Facts of every instrument a draft or a held position names.
    pub instruments: BTreeMap<String, InstrumentFacts>,
}

impl PlanMarket {
    /// The sector of `instrument`: its facts' sector, else
    /// [`UNCLASSIFIED_SECTOR`].
    fn sector_of(&self, instrument: &str) -> Result<SectorId, PlanError> {
        match self
            .instruments
            .get(instrument)
            .and_then(|facts| facts.sector.clone())
        {
            Some(sector) => Ok(sector),
            None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal),
        }
    }
}

/// Everything [`plan`] reads.
#[derive(Clone, Copy)]
pub struct PlanInput<'a> {
    /// The scan's triggers of this tick, in any order.
    pub drafts: &'a [EntryIntentDraft],
    /// The scan's registry after this tick's views.
    pub candidates: &'a CandidateRegistry,
    /// The active set the scan runs.
    pub active: &'a ActiveSet,
    /// The account every draft is planned for.
    pub account: &'a PlanAccount,
    /// Market facts of the drafts' instruments.
    pub market: &'a PlanMarket,
    /// Limits, fees and the quote tolerance.
    pub policy: &'a PlanPolicy,
    /// The mode the plans are handed off under.
    pub mode: ExecutionMode,
    /// The decision instant: the scan's, for the drafts it produced.
    pub at: Pit4,
    /// How many intents the execution outbox still takes this tick, after the
    /// frames the tick sends before this batch (module doc, "What the runner
    /// owes"). At most this many plans are granted.
    pub frame_budget: usize,
}

// ── outputs ──────────────────────────────────────────────────────────────────

/// A candidate move the runner applies to the scan's registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CandidateDirective {
    /// `TRIGGERED → ORDER_PENDING` under the intent (`ScanRuntime::mark_ordered`).
    MarkOrdered {
        /// The candidate.
        candidate: CandidateId,
        /// The persisted intent.
        intent_id: String,
    },
    /// `TRIGGERED → WATCH` (`ScanRuntime::release_trigger`), `reason.code()`
    /// becoming the why_not marker.
    ReleaseTrigger {
        /// The candidate.
        candidate: CandidateId,
        /// The refusal's last reason.
        reason: NoTradeReason,
    },
}

/// A draft the planner left alone: its candidate's record is no longer the
/// trigger it was produced from, or the order it asks for exists already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedDraft {
    /// The draft's candidate.
    pub candidate: CandidateId,
    /// `STALE_DRAFT`, `EXPIRED_DRAFT` or `ALREADY_ORDERED`.
    pub code: &'static str,
    /// What the record said.
    pub detail: String,
}

/// What one [`plan`] call decided, for one `commit_tick`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanBatch {
    /// Plans to reserve and hand off, in arbitration order.
    pub plans: Vec<ExecutionPlan>,
    /// Candidate moves, in draft order.
    pub directives: Vec<CandidateDirective>,
    /// No-trade rows, in draft order.
    pub no_trades: Vec<NoTradeRecord>,
    /// The batch's arbitration, when a request reached it.
    pub allocation: Option<AllocationCommit>,
    /// `CAPITAL_DECISION` and `ORDER_INTENT` links, in issuance order.
    pub links: Vec<TapeLink>,
    /// Drafts left alone, in draft order.
    pub skipped: Vec<SkippedDraft>,
}

/// Why a [`plan`] call refused as a whole: the runner's contract is broken
/// (gate 0). Nothing is returned and the sequence cursor is unchanged.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    /// The mode may not hand a plan off (`IntentHandoff::validate`).
    #[error("plan: execution mode {0} may not hand off an order")]
    UnsupportedMode(ExecutionMode),
    /// The account inputs contradict each other or the fee schedule.
    #[error("plan: account: {0}")]
    Account(String),
    /// The policy contradicts itself.
    #[error("plan: policy: {0}")]
    Policy(String),
    /// A draft contradicts itself, its instant or the batch.
    #[error("plan: draft {candidate}: {reason}")]
    Draft { candidate: String, reason: String },
    /// A draft's package is not the one the active set holds.
    #[error("plan: draft {candidate}: package {reason}")]
    Package { candidate: String, reason: String },
    /// A draft's links were issued after the supplied cursor.
    #[error("plan: sequence {supplied} is below the draft's {issued}")]
    SeqRegression { issued: u64, supplied: u64 },
    /// The engine delivery sequence would pass `u64::MAX`.
    #[error("plan: the engine delivery sequence is exhausted")]
    SeqExhausted,
    /// A constructor refused what this module built — a defect here.
    #[error("plan: internal contract broken: {0}")]
    Internal(String),
}

impl PlanError {
    /// Stable diagnostic code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedMode(_) => "UNSUPPORTED_MODE",
            Self::Account(_) => "ACCOUNT_CONTRACT",
            Self::Policy(_) => "POLICY_CONTRACT",
            Self::Draft { .. } => "DRAFT_MALFORMED",
            Self::Package { .. } => "PACKAGE_MISMATCH",
            Self::SeqRegression { .. } => "SEQ_REGRESSION",
            Self::SeqExhausted => "SEQ_EXHAUSTED",
            Self::Internal(_) => "INTERNAL",
        }
    }
}

fn internal(error: impl core::fmt::Display) -> PlanError {
    PlanError::Internal(error.to_string())
}

// ── identity ─────────────────────────────────────────────────────────────────

/// The intent an entry decided at `decided_at_ns` is ordered under:
/// `buy:<candidate_id>@<decided_at_ns>` — unique per entry decision, as the
/// entry link's `entry:<candidate_id>@<decided_at_ns>` is.
///
/// A `TRIGGERED` record's trigger instant is its `last_step_at_ns`, so a
/// restarted runner finds the intent a trigger was ordered under here.
pub fn entry_intent_id(candidate: &CandidateId, decided_at_ns: i64) -> String {
    format!("buy:{candidate}@{decided_at_ns}")
}

/// The lot an entry decided at `decided_at_ns` opens:
/// `lot:<candidate_id>@<decided_at_ns>`.
pub fn entry_lot_id(candidate: &CandidateId, decided_at_ns: i64) -> String {
    format!("lot:{candidate}@{decided_at_ns}")
}

// ── planning ─────────────────────────────────────────────────────────────────

/// A draft that passed gate 0, with what the other gates read.
struct Prepared<'a> {
    draft: &'a EntryIntentDraft,
    instrument: InstrumentId,
    /// The entry link: its id, key and fingerprint.
    entry_link: String,
    entry_key: OrderingKey,
    fingerprint: String,
    intent_id: String,
    lot_id: String,
    capital_id: String,
    pin: PackagePin,
    /// Every row's evidence before the account and the allocation.
    evidence: Vec<String>,
    /// The worst of what the planner read for the instrument.
    quality: Quality,
    /// What sizing reads, or why the draft's package or facts cannot be
    /// sized (gate 3's first two rows).
    usable: Result<Usable<'a>, Refusal>,
}

/// A draft whose package is sized by this planner and whose facts are the
/// account's.
struct Usable<'a> {
    facts: &'a InstrumentFacts,
    sizing: Sizing,
}

/// How the package sizes.
#[derive(Clone, Copy)]
enum Sizing {
    /// `RISK_BASED` at this many bp of capital per 1R.
    Risk { risk_bp: u32 },
    /// `TARGET_WEIGHT` toward this many bp of capital.
    TargetWeight { target_weight_bps: u32 },
}

impl Prepared<'_> {
    /// A refusal on what the planner read for the instrument.
    fn refusal(&self, reason: NoTradeReason, condition: String) -> Refusal {
        Refusal::new(reason, self.quality, condition)
    }
}

/// What a refusal before arbitration writes: a `POLICY_COUNTERFACTUAL` row.
#[derive(Clone)]
struct Refusal {
    reason: NoTradeReason,
    quality: Quality,
    condition: String,
}

impl Refusal {
    fn new(reason: NoTradeReason, quality: Quality, condition: String) -> Refusal {
        Refusal {
            reason,
            quality,
            condition,
        }
    }
}

/// Gates 2–5 of one draft: the sized request or its refusal; `Err` refuses the
/// batch.
type Judged = Result<Result<Sized, Refusal>, PlanError>;

/// A sized request.
struct Sized {
    qty: i64,
    limit: Price,
    /// The instrument's concentration bucket.
    sector: SectorId,
    budget_1r: i64,
    final_mult_ppm: i64,
    fee_budget: Money,
    requested: Money,
    exposure: Money,
    loss: Money,
    /// The ADV cap in shares; `None` = no ADV, not clipped.
    adv_cap_qty: Option<i64>,
    /// A replay without a quote passed the spread gate unobserved.
    spread_unobserved: bool,
}

/// What the gates made of one draft.
enum Outcome {
    Skip(SkippedDraft),
    Registered,
    Refused(Refusal),
    Request(Box<Sized>),
}

/// Plans the tick's drafts (module doc). `seq` advances by the links the batch
/// carries; on `Err` it is unchanged and nothing is returned.
pub fn plan(input: &PlanInput<'_>, seq: &mut u64) -> Result<PlanBatch, PlanError> {
    let PlanInput {
        drafts,
        candidates,
        account,
        policy,
        mode,
        at,
        frame_budget,
        ..
    } = *input;
    if !matches!(
        mode,
        ExecutionMode::Replay | ExecutionMode::Shadow | ExecutionMode::LiveDryRun
    ) {
        return Err(PlanError::UnsupportedMode(mode));
    }
    if account.snapshot.account_id().as_str() != account.account.account_id() {
        return Err(PlanError::Account(format!(
            "snapshot of {} for account {}",
            account.snapshot.account_id(),
            account.account.account_id()
        )));
    }
    if policy.fees.market() != account.account.market() {
        return Err(PlanError::Account(format!(
            "{} fees for a {} account",
            policy.fees.market().code(),
            account.account.market().code()
        )));
    }
    if policy.quote_max_age_ns <= 0 {
        return Err(PlanError::Policy(format!(
            "the quote tolerance must be positive, got {}ns",
            policy.quote_max_age_ns
        )));
    }
    let now = at.decision_at_ns();
    let base = account.snapshot.capital_base().map_err(internal)?.raw();

    let mut prepared = Vec::with_capacity(drafts.len());
    let mut seen = BTreeSet::new();
    for draft in drafts {
        if !seen.insert(draft.candidate_id.as_str()) {
            return Err(PlanError::Draft {
                candidate: draft.candidate_id.as_str().to_string(),
                reason: "two drafts for one candidate".to_string(),
            });
        }
        prepared.push(prepare(draft, input, *seq)?);
    }
    prepared.sort_by(|left, right| left.entry_key.cmp(&right.entry_key));
    if let Some(pair) = prepared
        .windows(2)
        .find(|pair| pair[0].entry_key == pair[1].entry_key)
    {
        return Err(PlanError::Draft {
            candidate: pair[1].draft.candidate_id.as_str().to_string(),
            reason: "shares its entry key with another draft".to_string(),
        });
    }

    let mut claimed: BTreeMap<String, CandidateId> = BTreeMap::new();
    let mut outcomes = Vec::with_capacity(prepared.len());
    for entry in &prepared {
        let outcome = match standing(entry, candidates, account, now) {
            Some(outcome) => outcome,
            None => match judge(entry, input, base, &claimed)? {
                Ok(sized) => {
                    claimed.insert(
                        entry.instrument.as_str().to_string(),
                        entry.draft.candidate_id.clone(),
                    );
                    Outcome::Request(Box::new(sized))
                }
                Err(refusal) => Outcome::Refused(refusal),
            },
        };
        outcomes.push(outcome);
    }

    // Gate 6: one arbitration over every sized request, in entry-key order,
    // held to the outbox's frame budget.
    let mut sized_at = Vec::new();
    let mut requests = Vec::new();
    for (index, (entry, outcome)) in prepared.iter().zip(&outcomes).enumerate() {
        if let Outcome::Request(sized) = outcome {
            sized_at.push(index);
            requests.push(request(entry, sized)?);
        }
    }
    let mut allocation = None;
    if !requests.is_empty() {
        let full = arbitrate(&account.snapshot, &requests, &policy.limits).map_err(internal)?;
        let keep = within_budget(&full, frame_budget);
        if keep == requests.len() {
            allocation = Some(full);
        } else {
            for &index in &sized_at[keep..] {
                outcomes[index] = Outcome::Refused(prepared[index].refusal(
                    NoTradeReason::SafetyDeny,
                    format!(
                        "OUTBOX_BACKPRESSURE: the execution outbox takes {frame_budget} more \
                         intents this tick and the batch's earlier grants use them"
                    ),
                ));
            }
            requests.truncate(keep);
            if keep > 0 {
                allocation = Some(
                    arbitrate(&account.snapshot, &requests, &policy.limits).map_err(internal)?,
                );
            }
        }
    }

    let mut batch = PlanBatch::default();
    let mut cursor = *seq;
    let account_ref = format!(
        "account:{}@{}",
        account.account.account_id(),
        account.snapshot.snapshot_revision()
    );
    let evidence = |entry: &Prepared<'_>| {
        let mut refs = entry.evidence.clone();
        refs.push(account_ref.clone());
        refs
    };
    let mut arbitrated = 0;
    for (entry, outcome) in prepared.iter().zip(outcomes) {
        let candidate = &entry.draft.candidate_id;
        match outcome {
            Outcome::Skip(skipped) => batch.skipped.push(skipped),
            Outcome::Registered => batch.directives.push(CandidateDirective::MarkOrdered {
                candidate: candidate.clone(),
                intent_id: entry.intent_id.clone(),
            }),
            Outcome::Refused(refusal) => {
                let row = policy_row(entry, at, &refusal, evidence(entry))?;
                release(&mut batch, entry, row, refusal.reason);
            }
            Outcome::Request(sized) => {
                let index = arbitrated;
                arbitrated += 1;
                let Some(allocation) = allocation.as_ref() else {
                    return Err(internal("a request without an allocation"));
                };
                let grant = allocation
                    .grants()
                    .get(index)
                    .filter(|grant| grant.request_id().as_str() == entry.intent_id)
                    .ok_or_else(|| internal("the allocation does not follow the request order"))?;
                let capital = capital_link(entry, &sized, grant.granted(), &mut cursor)?;
                let capital_id = capital.link_id.clone();
                batch.links.push(capital);
                let Some(denial) = grant.denial() else {
                    let (plan, order) =
                        entry_plan(entry, &sized, account, &capital_id, &mut cursor)?;
                    batch.plans.push(plan);
                    batch.links.push(order);
                    batch.directives.push(CandidateDirective::MarkOrdered {
                        candidate: candidate.clone(),
                        intent_id: entry.intent_id.clone(),
                    });
                    continue;
                };
                let mut refs = evidence(entry);
                refs.push(format!("allocation:{}", allocation.allocation_hash()));
                let alone = Contest {
                    prepared: &prepared,
                    requests: &requests,
                    allocation,
                    snapshot: &account.snapshot,
                    limits: &policy.limits,
                };
                let competing = alone.competitor(index, denial)?;
                let (row, reason) = capital_row(entry, at, &sized, denial, competing, refs)?;
                release(&mut batch, entry, row, reason);
            }
        }
    }
    batch.allocation = allocation.map(|allocation| {
        let record = allocation.record();
        AllocationCommit {
            allocation_id: format!("allocation:{}", record.input_digest),
            decided_at_ns: now,
            record,
        }
    });
    *seq = cursor;
    Ok(batch)
}

/// How many leading requests of `allocation` fit the frame budget: all of them
/// when it grants at most `budget`, else those before its `budget + 1`-th
/// grant.
fn within_budget(allocation: &Allocation, budget: usize) -> usize {
    let mut granted = 0;
    for (index, grant) in allocation.grants().iter().enumerate() {
        if grant.is_granted() {
            if granted == budget {
                return index;
            }
            granted += 1;
        }
    }
    allocation.grants().len()
}

/// Gate 0 for one draft (module doc, "Gates"), and what gate 3 reads of its
/// package and facts.
fn prepare<'a>(
    draft: &'a EntryIntentDraft,
    input: &PlanInput<'a>,
    seq: u64,
) -> Result<Prepared<'a>, PlanError> {
    let now = input.at.decision_at_ns();
    let candidate = &draft.candidate_id;
    let malformed = |reason: String| PlanError::Draft {
        candidate: candidate.as_str().to_string(),
        reason,
    };
    let entry = draft
        .decision
        .item(StepKind::EntryPmIntent)
        .ok_or_else(|| malformed("the decision carries no ENTRY_PM_INTENT link".to_string()))?;
    if draft.decision.item(StepKind::CapitalDecision).is_some()
        || draft.decision.item(StepKind::OrderIntent).is_some()
    {
        return Err(malformed(
            "the decision is past its entry intent".to_string(),
        ));
    }
    let stem = format!("{candidate}@{now}");
    if entry.id() != format!("entry:{stem}") {
        return Err(malformed(format!(
            "entry link {} was not decided at {now}",
            entry.id()
        )));
    }
    let entry_link = TapeLink::link_id_for(StepKind::EntryPmIntent, entry.id());
    if !draft.links.iter().any(|link| link.link_id == entry_link) {
        return Err(malformed(format!("its links do not carry {entry_link}")));
    }
    if entry.ordering().engine_delivery_seq > seq {
        return Err(PlanError::SeqRegression {
            issued: entry.ordering().engine_delivery_seq,
            supplied: seq,
        });
    }
    let scenario = &draft.scenario;
    let pin = &draft.pin;
    if scenario.candidate_id() != candidate
        || pin.strategy_package_id() != candidate.strategy_id()
        || pin.management_owner_strategy() != candidate.strategy_id()
        || pin.package_version() != candidate.strategy_version()
        || pin.scenario_id() != scenario.scenario_id()
        || pin.originating_scenario_revision() != scenario.revision()
        || pin.entry_decision_id() != entry.id()
    {
        return Err(malformed(
            "its pin, scenario and entry link name different decisions".to_string(),
        ));
    }
    let package_error = |reason: String| PlanError::Package {
        candidate: candidate.as_str().to_string(),
        reason,
    };
    let member = input
        .active
        .members
        .get(candidate.strategy_id())
        .ok_or_else(|| package_error("is not in the active set".to_string()))?;
    let compiled = &member.verified.compiled;
    if compiled.frozen.ir.identity.version != candidate.strategy_version()
        || compiled.package_hash != pin.package_hash()
    {
        return Err(package_error(format!(
            "{}@{} is loaded, the pin names {}@{}",
            compiled.package_hash,
            compiled.frozen.ir.identity.version,
            pin.package_hash(),
            pin.package_version()
        )));
    }

    let facts = input.market.instruments.get(candidate.instrument_id());
    let quality = facts.map_or(Quality::Missing, |facts| {
        worse_of(
            event_age(facts.last_market_event_ns, now).0,
            quote_state(facts.quote, input, now).0,
        )
    });
    let usable = usability(
        candidate,
        &compiled.frozen.ir.capital_policy,
        facts,
        draft,
        input.account,
        quality,
    );
    Ok(Prepared {
        draft,
        instrument: InstrumentId::new(candidate.instrument_id()).map_err(internal)?,
        entry_link,
        entry_key: entry.ordering().clone(),
        fingerprint: entry.semantic_fingerprint().to_string(),
        intent_id: entry_intent_id(candidate, now),
        lot_id: entry_lot_id(candidate, now),
        capital_id: format!("capital:{stem}"),
        pin: PackagePin::new(
            pin.strategy_package_id(),
            pin.package_hash(),
            pin.package_version(),
        )
        .map_err(internal)?,
        evidence: read_set_refs(draft.decision.market_fact_ids()),
        quality,
        usable,
    })
}

/// Gate 3's first two rows: the package is one this planner sizes, and the
/// instrument's facts are the account's to size with.
fn usability<'a>(
    candidate: &CandidateId,
    capital_policy: &CapitalPolicy,
    facts: Option<&'a InstrumentFacts>,
    draft: &EntryIntentDraft,
    account: &PlanAccount,
    quality: Quality,
) -> Result<Usable<'a>, Refusal> {
    let sizing = match capital_policy {
        CapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            ..
        } => Sizing::Risk {
            risk_bp: RISK_BUDGETS
                .iter()
                .find(|(reference, _)| *reference == risk_budget_policy_ref.as_str())
                .map(|(_, bp)| *bp)
                .ok_or_else(|| {
                    Refusal::new(
                        NoTradeReason::SafetyDeny,
                        quality,
                        format!(
                            "UNSUPPORTED_RISK_BUDGET: {risk_budget_policy_ref} of {} has no rate here",
                            candidate.strategy_id()
                        ),
                    )
                })?,
        },
        CapitalPolicy::TargetWeight {
            target_weight_bps,
            accumulation_plan_ref,
        } => {
            if !ACCUMULATION_PLANS.contains(&accumulation_plan_ref.as_str()) {
                return Err(Refusal::new(
                    NoTradeReason::SafetyDeny,
                    quality,
                    format!(
                        "UNSUPPORTED_ACCUMULATION_PLAN: {accumulation_plan_ref} of {} is not planned here",
                        candidate.strategy_id()
                    ),
                ));
            }
            Sizing::TargetWeight {
                target_weight_bps: *target_weight_bps,
            }
        }
        other => {
            return Err(Refusal::new(
                NoTradeReason::SafetyDeny,
                quality,
                format!(
                    "UNSUPPORTED_CAPITAL_POLICY: {} sizes by {}; RISK_BASED (STRATEGY.md §5-3) \
                     and TARGET_WEIGHT (§7-2) are planned",
                    candidate.strategy_id(),
                    other.kind_code()
                ),
            ));
        }
    };
    let instrument = candidate.instrument_id();
    let not_ready = |quality: Quality, condition: String| {
        Err(Refusal::new(
            NoTradeReason::DataNotReady,
            quality,
            condition,
        ))
    };
    let Some(facts) = facts else {
        return not_ready(
            Quality::Missing,
            format!("no market facts for {instrument}"),
        );
    };
    let market = account.account.market();
    if facts.market != market {
        return not_ready(
            Quality::Unsupported,
            format!(
                "MARKET_MISMATCH: facts of a {} instrument for a {} account",
                facts.market.code(),
                market.code()
            ),
        );
    }
    let scale = account.snapshot.scale();
    let coordinates = draft.scenario.coordinates();
    let prices = [
        Some(coordinates.entry()),
        coordinates.stop(),
        coordinates.target(),
    ];
    if prices
        .iter()
        .flatten()
        .chain(facts.adv_turnover.as_ref())
        .any(|amount| amount.scale() != scale)
    {
        return not_ready(
            Quality::Unsupported,
            format!(
                "SCALE_MISMATCH: scenario prices and ADV must be at the account's money scale {scale}"
            ),
        );
    }
    if let Some(adv) = facts.adv_turnover
        && adv.raw() < 0
    {
        return not_ready(
            Quality::Conflicted,
            format!("ADV {} of {instrument} is negative", adv.raw()),
        );
    }
    Ok(Usable { facts, sizing })
}

/// Whether the candidate's record is still the draft's trigger; `None` = it
/// is, and the intent is not registered: plan it.
fn standing(
    entry: &Prepared<'_>,
    candidates: &CandidateRegistry,
    account: &PlanAccount,
    now: i64,
) -> Option<Outcome> {
    let candidate = &entry.draft.candidate_id;
    let skip = |code: &'static str, detail: String| {
        Some(Outcome::Skip(SkippedDraft {
            candidate: candidate.clone(),
            code,
            detail,
        }))
    };
    let Some(record) = candidates.get(candidate) else {
        return skip(
            "STALE_DRAFT",
            "the registry holds no such candidate".to_string(),
        );
    };
    if !record.is_open() {
        return skip("STALE_DRAFT", "the candidate is closed".to_string());
    }
    if record.scenario() != Some(&entry.draft.scenario) {
        return skip(
            "STALE_DRAFT",
            "the candidate carries another scenario".to_string(),
        );
    }
    match record.entry() {
        Some(EntryState::Triggered) => {}
        Some(EntryState::OrderPending) => {
            return match record.order() {
                Some(order) if order.intent_id == entry.intent_id => skip(
                    "ALREADY_ORDERED",
                    format!("ordered under {} at {}", order.intent_id, order.at_ns),
                ),
                _ => skip(
                    "STALE_DRAFT",
                    "the candidate is ordered under another intent".to_string(),
                ),
            };
        }
        other => {
            return skip(
                "STALE_DRAFT",
                format!("the entry is {}", other.map_or("absent", EntryState::code)),
            );
        }
    }
    if now < record.floor_ns() {
        return skip(
            "STALE_DRAFT",
            format!("the record's floor {} is after {now}", record.floor_ns()),
        );
    }
    if record.revision() == u32::MAX {
        return skip(
            "STALE_DRAFT",
            "the record's revision is exhausted".to_string(),
        );
    }
    if now >= entry.draft.scenario.coordinates().expiry_at_ns() {
        return skip(
            "EXPIRED_DRAFT",
            "the scenario expired; the scan's TTL closes it".to_string(),
        );
    }
    if account.registered_intents.contains(&entry.intent_id) {
        return Some(Outcome::Registered);
    }
    None
}

/// The market event's quality at `now` and, when it refuses, why.
fn event_age(last_event_ns: Option<i64>, now: i64) -> (Quality, Option<String>) {
    let Some(last) = last_event_ns else {
        return (
            Quality::Missing,
            Some("no market event observed".to_string()),
        );
    };
    let age = i128::from(now) - i128::from(last);
    if age < 0 {
        (
            Quality::Missing,
            Some(format!(
                "market event at {last} is after the decision instant"
            )),
        )
    } else if age >= i128::from(ENTRY_BLOCK_TIER_NS) {
        (
            Quality::Stale,
            Some(format!(
                "market event {age}ns old, new risk stops at {ENTRY_BLOCK_TIER_NS}ns (STRATEGY.md §8)"
            )),
        )
    } else {
        (Quality::Healthy, None)
    }
}

/// The quote's quality at `now` and, when it refuses, why — preflight check
/// 13's order for an order that is not a protective exit: age first, then
/// quality. A replay without a quote is `HEALTHY` with nothing to use: the
/// spread is not observed.
fn quote_state(
    quote: Option<PreflightQuote>,
    input: &PlanInput<'_>,
    now: i64,
) -> (Quality, Option<String>) {
    let Some(quote) = quote else {
        return if input.mode == ExecutionMode::Replay {
            (Quality::Healthy, None)
        } else {
            (Quality::Missing, Some("quote absent".to_string()))
        };
    };
    let age = i128::from(now) - i128::from(quote.as_of_ns());
    let tolerance = input.policy.quote_max_age_ns;
    if age < 0 {
        (
            Quality::Missing,
            Some(format!(
                "quote as of {} is after the decision instant",
                quote.as_of_ns()
            )),
        )
    } else if age > i128::from(tolerance) {
        (
            Quality::Stale,
            Some(format!(
                "quote {age}ns old, the venue's preflight accepts {tolerance}ns"
            )),
        )
    } else if quote.quality() != Quality::Healthy {
        (
            quote.quality(),
            Some(format!("quote quality {}", quote.quality().code())),
        )
    } else {
        (Quality::Healthy, None)
    }
}

/// Gates 2–5 for one draft: the sized request, or the refusal.
fn judge(
    entry: &Prepared<'_>,
    input: &PlanInput<'_>,
    base: i64,
    claimed: &BTreeMap<String, CandidateId>,
) -> Judged {
    if let Some(condition) = input.account.block() {
        return Ok(Err(entry.refusal(NoTradeReason::SafetyDeny, condition)));
    }
    let usable = match &entry.usable {
        Ok(usable) => usable,
        Err(refusal) => return Ok(Err(refusal.clone())),
    };
    match (
        usable.sizing,
        instrument_gate(entry, usable, input, claimed),
    ) {
        (_, Err(refusal)) => Ok(Err(refusal)),
        (Sizing::Risk { risk_bp }, Ok(stop)) => match stop {
            Some(stop) => size(entry, usable, input, base, stop, risk_bp),
            None => Err(internal("a RISK_BASED draft passed gate 3 without a stop")),
        },
        (Sizing::TargetWeight { target_weight_bps }, Ok(_)) => {
            size_tranche_one(entry, usable, input, base, target_weight_bps)
        }
    }
}

/// Gate 3's instrument rows: the instrument may take new risk now. `Ok` is
/// the scenario's stop — required of `RISK_BASED`, absent from ACCUMULATE
/// (§7-2 "stop 이 없으므로").
fn instrument_gate(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    claimed: &BTreeMap<String, CandidateId>,
) -> Result<Option<Price>, Refusal> {
    let safety = |condition: String| Err(entry.refusal(NoTradeReason::SafetyDeny, condition));
    let now = input.at.decision_at_ns();
    let account = input.account;
    let facts = usable.facts;
    let instrument = entry.instrument.as_str();
    match facts.session {
        Some(SessionState::Regular) => {}
        Some(session) => {
            return safety(format!(
                "session {}: new risk only in REGULAR (KR 09:00-15:20, US 09:30-16:00)",
                session.code()
            ));
        }
        None => return safety(format!("the calendar has no session verdict at {now}")),
    }
    if !account.fresh_instruments.contains(instrument) {
        return safety(format!(
            "broker truth of {instrument} is not MATCHED and valid at {now}"
        ));
    }
    if account
        .snapshot
        .positions()
        .iter()
        .any(|position| position.instrument() == &entry.instrument)
    {
        return safety(format!("{instrument} is already held"));
    }
    if account.occupied_instruments.contains(instrument) {
        return safety(format!("{instrument} has a working BUY"));
    }
    if let Some(earlier) = claimed.get(instrument) {
        return safety(format!(
            "{instrument} is sized earlier in this batch by {earlier}"
        ));
    }
    let scenario = &entry.draft.scenario;
    let stop = scenario.coordinates().stop();
    if stop.is_none() && matches!(usable.sizing, Sizing::Risk { .. }) {
        return safety(format!(
            "scenario {}@{} has no price stop (HARD_GATE)",
            scenario.scenario_id(),
            scenario.revision()
        ));
    }
    match &facts.disclosure {
        DisclosureGate::NotApplicable | DisclosureGate::Clear { .. } => {}
        DisclosureGate::Blocked { source, hit } => {
            return safety(format!(
                "DISCLOSURE_BLOCK: {} in {source} (A11 HARD_GATE)",
                hit.describe()
            ));
        }
        DisclosureGate::Unknown { reason } => {
            return Err(Refusal::new(
                NoTradeReason::DataNotReady,
                Quality::Missing,
                format!("DISCLOSURE_UNKNOWN: {reason} (A11 HARD_GATE)"),
            ));
        }
    }
    for (quality, condition) in [
        event_age(facts.last_market_event_ns, now),
        quote_state(facts.quote, input, now),
    ] {
        if let Some(condition) = condition {
            return Err(Refusal::new(
                NoTradeReason::DataNotReady,
                quality,
                condition,
            ));
        }
    }
    Ok(stop)
}

/// Gates 4 and 5: the limit, the stop's width, reward/risk and the size the
/// 1R budget, ADV and the notional cap leave (module doc, "Sizing").
fn size(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    stop: Price,
    risk_bp: u32,
) -> Judged {
    let refuse =
        |reason: NoTradeReason, condition: String| Ok(Err(entry.refusal(reason, condition)));
    let facts = usable.facts;
    let coordinates = entry.draft.scenario.coordinates();
    let archetype = chase_archetype(facts.family);
    let limit = match chase_limit(
        coordinates.entry(),
        archetype,
        input.account.account.market(),
    ) {
        Ok(limit) => limit,
        Err(reason) => {
            return refuse(
                NoTradeReason::SafetyDeny,
                format!(
                    "the {} chase limit of entry {} cannot be placed: {reason}",
                    archetype.code(),
                    coordinates.entry().raw()
                ),
            );
        }
    };
    if limit.raw() <= stop.raw() {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "limit {} ({} cap on entry {}) is not above stop {}",
                limit.raw(),
                archetype.code(),
                coordinates.entry().raw(),
                stop.raw()
            ),
        );
    }
    let limit_raw = i128::from(limit.raw());
    let risk = limit_raw - i128::from(stop.raw());
    if risk * BP > i128::from(MAX_STOP_WIDTH_BP) * limit_raw {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "STOP_TOO_WIDE: stop {} is {risk} below limit {}, wider than \
                 {MAX_STOP_WIDTH_BP} bp of it (STRATEGY.md §6)",
                stop.raw(),
                limit.raw()
            ),
        );
    }
    let rr_ppm = match coordinates.target() {
        None => PPM,
        Some(target) => {
            let reward = i128::from(target.raw()) - limit_raw;
            if 2 * reward < 3 * risk {
                return refuse(
                    NoTradeReason::SafetyDeny,
                    format!(
                        "reward/risk ({} - {}) / {risk} is below 1.5 (STRATEGY.md §5-1 floor)",
                        target.raw(),
                        limit.raw()
                    ),
                );
            }
            if reward < 3 * risk { RR_HALF_PPM } else { PPM }
        }
    };
    // Grade, volatility, regime and overheat have no producer: each is 1.0.
    let final_mult = rr_ppm.clamp(MULT_MIN_PPM, MULT_MAX_PPM);
    let base = i128::from(base);
    let risk_bp_wide = i128::from(risk_bp);
    let mut qty = base * risk_bp_wide * final_mult / (BP * PPM * risk);
    if qty < 1 {
        return refuse(
            NoTradeReason::CapitalDeny,
            format!(
                "1R {risk_bp} bp of {base} x {final_mult} ppm / risk {risk} per share is below one share"
            ),
        );
    }

    if let Some(condition) = spread_refusal(facts.quote) {
        return refuse(NoTradeReason::LiquidityDeny, condition);
    }
    let adv_cap_qty = match facts.adv_turnover {
        None => None,
        Some(adv) => {
            let cap = i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / BP;
            let cap_qty = cap / limit_raw;
            qty = qty.min(cap_qty);
            if qty < 1 {
                return refuse(
                    NoTradeReason::LiquidityDeny,
                    format!(
                        "{ADV_PARTICIPATION_BP} bp of ADV {} is {cap}, below one share at {}",
                        adv.raw(),
                        limit.raw()
                    ),
                );
            }
            Some(i64::try_from(cap_qty).map_err(internal)?)
        }
    };
    let policy = input.policy;
    let cap = base * i128::from(policy.limits.per_instrument_ppm()) / PPM;
    qty = qty.min(cap / limit_raw);
    if qty < 1 {
        return refuse(
            NoTradeReason::CapitalDeny,
            format!(
                "the notional cap {} ppm of {base} is {cap}, below one share at {}",
                policy.limits.per_instrument_ppm(),
                limit.raw()
            ),
        );
    }

    let scale = input.account.snapshot.scale();
    let money = |raw: i128| -> Result<Money, PlanError> {
        Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
    };
    let notional = qty * limit_raw;
    let fee_budget = money(fee_budget(notional, qty, &policy.fees))?;
    let sector = match &facts.sector {
        Some(sector) => sector.clone(),
        None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal)?,
    };
    Ok(Ok(Sized {
        qty: i64::try_from(qty).map_err(internal)?,
        limit,
        sector,
        budget_1r: i64::try_from(base * risk_bp_wide / BP).map_err(internal)?,
        final_mult_ppm: i64::try_from(final_mult).map_err(internal)?,
        requested: money(notional + i128::from(fee_budget.raw()))?,
        exposure: money(notional)?,
        loss: money(qty * risk)?,
        fee_budget,
        adv_cap_qty,
        spread_unobserved: facts.quote.is_none(),
    }))
}

/// The spread gate: a quote wider than [`MAX_SPREAD_BP`] of its mid.
fn spread_refusal(quote: Option<PreflightQuote>) -> Option<String> {
    let quote = quote?;
    let bid = i128::from(quote.bid().raw());
    let ask = i128::from(quote.ask().raw());
    (2 * BP * (ask - bid) > i128::from(MAX_SPREAD_BP) * (ask + bid))
        .then(|| format!("spread {bid}/{ask} is wider than {MAX_SPREAD_BP} bp of the mid"))
}

/// Gate 4T: an ACCUMULATE package's first tranche (module doc, "ACCUMULATE
/// sizing") — sized by the kernel, then refused `ACCUMULATE_UNMANAGED` with
/// its numbers.
fn size_tranche_one(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    target_weight_bps: u32,
) -> Judged {
    let refuse =
        |reason: NoTradeReason, condition: String| Ok(Err(entry.refusal(reason, condition)));
    let facts = usable.facts;
    let instrument = entry.instrument.as_str();
    let Some(grade) = facts.hidden_gem_grade else {
        return Ok(Err(Refusal::new(
            NoTradeReason::DataNotReady,
            Quality::Missing,
            format!("HIDDEN_GEM.GRADE of {instrument} is not decided at the instant"),
        )));
    };
    let market = input.account.account.market();
    let entry_price = entry.draft.scenario.coordinates().entry();
    let limit = match round_to_market_tick(market, entry_price, RoundMode::Down) {
        Ok(limit) if limit.raw() > 0 => limit,
        Ok(limit) => {
            return refuse(
                NoTradeReason::SafetyDeny,
                format!(
                    "the limit {} of entry {} is not positive",
                    limit.raw(),
                    entry_price.raw()
                ),
            );
        }
        Err(error) => {
            return refuse(
                NoTradeReason::SafetyDeny,
                format!(
                    "the limit of entry {} cannot be placed: {error}",
                    entry_price.raw()
                ),
            );
        }
    };
    if let Some(condition) = spread_refusal(facts.quote) {
        return refuse(NoTradeReason::LiquidityDeny, condition);
    }
    let others = input
        .account
        .snapshot
        .positions()
        .iter()
        .filter(|position| position.instrument() != &entry.instrument)
        .map(|position| i128::from(position.notional().raw()))
        .collect();
    let sizing = TrancheSizing {
        capital_base: i128::from(base),
        target_weight_bps,
        plan_target: None,
        grade,
        regime_ppm: None,
        limit: i128::from(limit.raw()),
        adv_turnover: facts.adv_turnover.map(|adv| i128::from(adv.raw())),
        // Gate 3 refused a held instrument or one with a working BUY.
        held: 0,
        others,
    };
    match size_tranche(&sizing) {
        Err(refusal) => {
            let reason = match refusal.code {
                "CAPITAL_DENY" => NoTradeReason::CapitalDeny,
                "LIQUIDITY_DENY" => NoTradeReason::LiquidityDeny,
                _ => NoTradeReason::SafetyDeny,
            };
            refuse(
                reason,
                format!("ACCUMULATE tranche 1/{TRANCHES}: {}", refusal.why),
            )
        }
        Ok(sized) => refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "ACCUMULATE_UNMANAGED: tranche 1/{TRANCHES} sized {} at limit {} (target {} = \
                 {target_weight_bps} bp of {base}, scheduled {}, grade {} x regime {} = {} ppm, \
                 amount {}{}{}) — no ACCUMULATE lot management exists (manage.rs refuses the \
                 lot), so nothing is reserved or ordered",
                sized.qty,
                limit.raw(),
                sized.target,
                sized.scheduled,
                grade.code(),
                if sized.regime_neutral {
                    "1.0 (no producer)"
                } else {
                    "given"
                },
                sized.mult_ppm,
                sized.amount,
                if sized.adv_clipped {
                    ", ADV-clipped"
                } else {
                    ""
                },
                if sized.cap_clipped {
                    ", cap-clipped"
                } else {
                    ""
                },
            ),
        ),
    }
}

/// `tick_floor(entry × (10_000 + cap) / 10_000)` on the market's grid.
fn chase_limit(entry: Price, archetype: ChaseArchetype, market: MarketId) -> Result<Price, String> {
    let raw = i128::from(entry.raw()) * (BP + i128::from(archetype.cap_bp())) / BP;
    let raw = i64::try_from(raw).map_err(|_| "the chase limit leaves i64".to_string())?;
    let capped = Price::new(raw, entry.scale()).map_err(|error| error.to_string())?;
    round_to_market_tick(market, capped, RoundMode::Down).map_err(|error| error.to_string())
}

/// `ceil(notional × commission) + (qty − 1)` at the account's scale: the
/// venue's `BUY` fee (`FeeSchedule::fill_fee`) of the whole order at its limit,
/// plus the rounding the venue adds when it charges each fill its own fee
/// rounded up — at most one unit less than one per fill, and `qty` shares fill
/// in at most `qty` fills (module doc, "Sizing").
fn fee_budget(notional: i128, qty: i128, fees: &FeeSchedule) -> i128 {
    let rate = match fees {
        FeeSchedule::Kr(model) => model.commission_rate(),
        FeeSchedule::Us(model) => model.commission_rate(),
    };
    let unit = 10_i128.pow(u32::from(rate.scale()));
    let product = notional * i128::from(rate.raw());
    (product + unit - 1).div_euclid(unit) + (qty - 1)
}

/// The arbitration request of one sized draft.
fn request(entry: &Prepared<'_>, sized: &Sized) -> Result<ArbitrationRequest, PlanError> {
    let scenario = &entry.draft.scenario;
    let body =
        CapitalRequestBody::risk_based(Some(sized.loss), PLANNED_TRANCHES).map_err(internal)?;
    let capital = CapitalRequest::new(
        scenario.scenario_id().to_string(),
        scenario.revision(),
        scenario.horizon(),
        sized.requested,
        sized.exposure,
        body,
    )
    .map_err(internal)?;
    ArbitrationRequest::new(
        RequestId::new(entry.intent_id.clone()).map_err(internal)?,
        entry.entry_key.clone(),
        entry.instrument.clone(),
        sized.sector.clone(),
        capital,
    )
    .map_err(internal)
}

/// One arbitrated batch, as a refused request is judged against it.
struct Contest<'a> {
    prepared: &'a [Prepared<'a>],
    requests: &'a [ArbitrationRequest],
    allocation: &'a Allocation,
    snapshot: &'a AccountSnapshot,
    limits: &'a ConcentrationLimits,
}

impl Contest<'_> {
    /// The candidate that took what request `index` was refused, when the
    /// request alone on the same snapshot would have been granted: the latest
    /// earlier grant on the axis `denial` names — any grant for cash and
    /// pending exposure, the same instrument or sector for those. `None` when
    /// the request is refused alone as well.
    fn competitor(
        &self,
        index: usize,
        denial: DenialReason,
    ) -> Result<Option<CandidateId>, PlanError> {
        let refused = &self.requests[index];
        let alone = arbitrate(self.snapshot, std::slice::from_ref(refused), self.limits)
            .map_err(internal)?;
        if !alone.grants().iter().all(|grant| grant.is_granted()) {
            return Ok(None);
        }
        let shares_axis = |other: &ArbitrationRequest| match denial {
            DenialReason::InsufficientCash | DenialReason::PendingExposureLimit => true,
            DenialReason::InstrumentConcentration => other.instrument() == refused.instrument(),
            DenialReason::SectorConcentration => other.sector() == refused.sector(),
        };
        let earlier = self.allocation.grants()[..index]
            .iter()
            .zip(&self.requests[..index])
            .rev()
            .find(|(grant, other)| grant.is_granted() && shares_axis(other))
            .map(|(grant, _)| grant.request_id().as_str())
            .ok_or_else(|| {
                internal("granted alone and refused in the batch with no earlier grant")
            })?;
        self.prepared
            .iter()
            .find(|entry| entry.intent_id == earlier)
            .map(|entry| Some(entry.draft.candidate_id.clone()))
            .ok_or_else(|| internal("a grant without its draft"))
    }
}

/// The `CAPITAL_DECISION` link of one arbitrated request.
fn capital_link(
    entry: &Prepared<'_>,
    sized: &Sized,
    granted: Money,
    cursor: &mut u64,
) -> Result<TapeLink, PlanError> {
    let money_scale = sized.requested.scale();
    let mut numbers = vec![
        number("qty", i128::from(sized.qty), 0)?,
        number("limit", i128::from(sized.limit.raw()), sized.limit.scale())?,
        number("requested", i128::from(sized.requested.raw()), money_scale)?,
        number("granted", i128::from(granted.raw()), granted.scale())?,
        number("budget_1r", i128::from(sized.budget_1r), money_scale)?,
        number("final_mult", i128::from(sized.final_mult_ppm), 6)?,
    ];
    numbers.push(match sized.adv_cap_qty {
        Some(cap) => number("adv_cap_qty", i128::from(cap), 0)?,
        None => number("adv_absent", 1, 0)?,
    });
    if sized.spread_unobserved {
        numbers.push(number("spread_unobserved", 1, 0)?);
    }
    link(
        entry,
        StepKind::CapitalDecision,
        &entry.capital_id,
        EventPayloadKind::Scenario,
        numbers,
        &entry.entry_link,
        cursor,
    )
}

/// The plan of one granted request and its `ORDER_INTENT` link under
/// `capital_link_id`. The plan must form an order (gate 7): a refusal here is
/// a defect of the gates before it.
fn entry_plan(
    entry: &Prepared<'_>,
    sized: &Sized,
    account: &PlanAccount,
    capital_link_id: &str,
    cursor: &mut u64,
) -> Result<(ExecutionPlan, TapeLink), PlanError> {
    let order = link(
        entry,
        StepKind::OrderIntent,
        &entry.intent_id,
        EventPayloadKind::Execution,
        vec![
            number("qty", i128::from(sized.qty), 0)?,
            number("limit", i128::from(sized.limit.raw()), sized.limit.scale())?,
            number(
                "fee_budget",
                i128::from(sized.fee_budget.raw()),
                sized.fee_budget.scale(),
            )?,
        ],
        capital_link_id,
        cursor,
    )?;
    let pin = &entry.draft.pin;
    let intent = StrategyIntent::new(
        IntentId::new(entry.intent_id.clone()).map_err(internal)?,
        StrategyId::new(pin.management_owner_strategy()).map_err(internal)?,
        pin.clone(),
        Some(LotId::new(entry.lot_id.clone()).map_err(internal)?),
        account.account.clone(),
        entry.instrument.clone(),
        Side::Buy,
        Qty::new(sized.qty, 0).map_err(internal)?,
        Some(sized.limit),
        order.item.ordering().clone(),
    )
    .map_err(internal)?
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    let plan = ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: account.snapshot.snapshot_revision(),
        expected_position_revision: 0,
        purpose: Purpose::Add,
        tif: TimeInForce::Day,
        reservation_price: sized.limit,
        fee_budget: sized.fee_budget,
        decision: entry.draft.decision.clone(),
    };
    plan.order()
        .map_err(|error| internal(format!("{} forms no order: {error}", entry.intent_id)))?;
    Ok((plan, order))
}

/// One planner link under `parent`, keyed by the next sequence value.
fn link(
    entry: &Prepared<'_>,
    kind: StepKind,
    id: &str,
    payload: EventPayloadKind,
    numbers: Vec<NumericObservation>,
    parent: &str,
    cursor: &mut u64,
) -> Result<TapeLink, PlanError> {
    *cursor = cursor.checked_add(1).ok_or(PlanError::SeqExhausted)?;
    let ordering = OrderingKey {
        engine_delivery_seq: *cursor,
        priority_class: payload.priority_class().as_u8(),
        source_seq: entry.entry_key.source_seq,
        stable_id: id.to_string(),
    };
    let item =
        StepItem::new(kind, id, entry.fingerprint.clone(), ordering, numbers).map_err(internal)?;
    Ok(TapeLink::new(Some(parent.to_string()), Vec::new(), item))
}

fn number(label: &str, raw: i128, scale: u8) -> Result<NumericObservation, PlanError> {
    NumericObservation::new(label, raw, scale).map_err(internal)
}

/// The draft of every row of `entry`, its class axes empty.
fn row_draft(
    entry: &Prepared<'_>,
    at: Pit4,
    counterfactual: Counterfactual,
    reasons: Vec<NoTradeReason>,
    data_quality: Quality,
    evidence_refs: Vec<String>,
) -> NoTradeRecordDraft {
    NoTradeRecordDraft {
        candidate_id: entry.draft.candidate_id.clone(),
        instrument_id: entry.instrument.clone(),
        decided_at: at,
        counterfactual,
        reasons,
        evidence_refs,
        data_quality,
        strategy_package: entry.pin.clone(),
        missing_condition: None,
        capital_denial: None,
        competing_opportunity: None,
        order_ref: None,
    }
}

/// The `POLICY_COUNTERFACTUAL` row of a refusal before arbitration.
fn policy_row(
    entry: &Prepared<'_>,
    at: Pit4,
    refusal: &Refusal,
    evidence: Vec<String>,
) -> Result<NoTradeRecord, PlanError> {
    let mut draft = row_draft(
        entry,
        at,
        Counterfactual::Policy,
        vec![refusal.reason],
        refusal.quality,
        evidence,
    );
    draft.missing_condition = Some(refusal.condition.clone());
    NoTradeRecord::new(draft).map_err(internal)
}

/// The `CAPITAL_COUNTERFACTUAL` row of an arbitration refusal, and the reason
/// the trigger is released with: `COMPETING_OPPORTUNITY` when another
/// candidate took the capital, else `CAPITAL_DENY`.
fn capital_row(
    entry: &Prepared<'_>,
    at: Pit4,
    sized: &Sized,
    denial: DenialReason,
    competing: Option<CandidateId>,
    evidence: Vec<String>,
) -> Result<(NoTradeRecord, NoTradeReason), PlanError> {
    let mut reasons = vec![NoTradeReason::CapitalDeny];
    if competing.is_some() {
        reasons.push(NoTradeReason::CompetingOpportunity);
    }
    let reason = reasons[reasons.len() - 1];
    let mut draft = row_draft(
        entry,
        at,
        Counterfactual::Capital,
        reasons,
        entry.quality,
        evidence,
    );
    draft.capital_denial = Some(
        CapitalDenial::new(
            denial.code(),
            sized.requested,
            Money::new(0, sized.requested.scale()).map_err(internal)?,
        )
        .map_err(internal)?,
    );
    draft.competing_opportunity = competing;
    Ok((NoTradeRecord::new(draft).map_err(internal)?, reason))
}

/// A refused draft: its row, and the move back to `WATCH` with `reason`.
fn release(batch: &mut PlanBatch, entry: &Prepared<'_>, row: NoTradeRecord, reason: NoTradeReason) {
    batch.no_trades.push(row);
    batch.directives.push(CandidateDirective::ReleaseTrigger {
        candidate: entry.draft.candidate_id.clone(),
        reason,
    });
}
