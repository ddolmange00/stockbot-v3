//! A person's orders as the runner places them (`plan/impl/STAGE-BOUNDARIES.md` §9-3, lead 6e
//! 2026-10-14): the package and the ids of a person's lot, a market buy's ceiling, the codes a
//! person's order handoff is resolved under, and the entry a `NEW_ENTRY` opens.
//!
//! # A person's lot
//!
//! Every lot a person opens is pinned to [`HUMAN_MANUAL`] (`strategies/packages/HUMAN_MANUAL`):
//! no discovery rule, `SWING_PM_V4` management. Its candidate is
//! `<instrument>:HUMAN_MANUAL@<version>:CMD-<command>:DAYS:1` ([`candidate_id`], the command id
//! made a candidate scope by [`command_scope`]); its intent and lot are the planner's ids under
//! that candidate at the decision instant ([`super::plan::entry_intent_id`],
//! [`super::plan::entry_lot_id`]), always with the account's `#` suffix — the lot never moves a
//! scan candidate. Its scenario is built from the command: entry = the limit (a market buy's
//! ceiling), stop = the person's stop line `H`. Its book is the account's person's book —
//! `MANUAL_LIVE` on a live account, `SHADOW` otherwise — and its actor `HUMAN` (lead 6e decision
//! 2).
//!
//! # A market buy's ceiling (lead 6e X2)
//!
//! A person's `MARKET` buy goes out as a marketable `LIMIT` at `reservation × (1 + cap)`, floored
//! onto the market's tick grid so it never passes the cap ([`market_ceiling`]): the cap is
//! `HUMAN_MANUAL`'s `execution_requirements.chase_cap_pct` ([`chase_cap_ppm`]), the reservation the
//! best ask the runner's gates read at the tick that issues it. The lot's 1R is frozen on the
//! ceiling, so committed risk never passes it whatever the fill (`RiskBudgetFixed`); the per-share R
//! breakeven, trail and the MFE read stays the fill's (`managed_risk`). What a move past the
//! ceiling leaves rests there, a working order the person can cancel or correct. The desk's
//! preview computes the same ceiling from the same package ([`ActiveChaseCap`]).

use rusqlite::Connection;
use stock_data::tick::round_to_market_tick;
use stock_domain::candidate::CandidateId;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};
use stock_domain::scenario::{Horizon, Invalidation, ScenarioCoordinates, ScenarioEnvelope};
use stock_domain::sqlite::registry;
use stock_execution::{
    AccountKey, FeeSchedule, IntentId, LotId, PriceBand, StrategyId, StrategyIntent, TimeInForce,
};
use stock_position::{Purpose, Side};
use stock_runtime::event::{EventId, EventPayloadKind};
use stock_runtime::tape::{NumericObservation, StepItem, StepKind, TapeLink};
use stock_strategy::ir::{CompiledPackage, NormalizedStrategyIr, RuntimeState};
use stock_strategy::registry::store;

use super::plan::{entry_intent_id, entry_lot_id, fee_budget};
use super::scan::{DraftSource, EntryIntentDraft, draft_from};
use crate::execution::{CapitalView, ExecutionPlan, KillView};

/// The package of every lot a person opens.
pub const HUMAN_MANUAL: &str = "HUMAN_MANUAL";

// ── how a person's order handoff is resolved (runtime.sqlite generation 26) ──

/// `ISSUED`: a person's entry or add went out (cause = its intent id).
pub const HUMAN_ORDER_ISSUED: &str = "HUMAN_ORDER_ISSUED";
/// `ISSUED`: a person's cancel went out (cause = the cancelled intent id).
pub const HUMAN_CANCEL_SENT: &str = "HUMAN_CANCEL_SENT";
/// `ISSUED`: a correction's replacement went out (cause = the new intent id).
pub const MODIFY_REPLACED: &str = "MODIFY_REPLACED";
/// `FILL`: fills before the cancel's acknowledgement left nothing to replace.
pub const MODIFY_FILLED_NO_REPLACE: &str = "MODIFY_FILLED_NO_REPLACE";
/// `REFUSED`: the venue refused a correction's cancel; the original order stands.
pub const MODIFY_CANCEL_REFUSED: &str = "MODIFY_CANCEL_REFUSED";
/// `REFUSED`: a correction's cancel was acknowledged and its replacement could not be issued: the
/// order is gone.
pub const MODIFY_REPLACE_REFUSED: &str = "MODIFY_REPLACE_REFUSED";
/// `REFUSED` (and an evaluate refusal's detail prefix): the instrument has no actionable confluence
/// in the runner's view, so the playbook the person chose has no zones to run on.
pub const HUMAN_PLAYBOOK_ZONES_UNREAD: &str = "HUMAN_PLAYBOOK_ZONES_UNREAD";
/// `REFUSED` (and an evaluate refusal's detail prefix): the playbook's `X` is not above the stop
/// line.
pub const HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP: &str = "HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP";
/// `REFUSED`: a market buy has no usable ask to reserve on (cause = [`QUOTE_ABSENT`] or
/// [`QUOTE_UNUSABLE`]).
pub const HUMAN_QUOTE_UNUSABLE: &str = "HUMAN_QUOTE_UNUSABLE";
/// `REFUSED`: the account's brakes (cause = the brake: `KILL_ENGAGED`, `NEW_RISK_PAUSED`,
/// `KILL_SCOPE_ENGAGED`, …).
pub const HUMAN_ORDER_BLOCKED: &str = "HUMAN_ORDER_BLOCKED";
/// `REFUSED`: the runner cannot form the order (cause = why).
pub const HUMAN_ORDER_UNPLACEABLE: &str = "HUMAN_ORDER_UNPLACEABLE";
/// `REFUSED`: a cancel's or a correction's order ended before the runner acted (cause = its state).
pub const HUMAN_ORDER_ENDED: &str = "HUMAN_ORDER_ENDED";
/// A cause of [`HUMAN_ORDER_UNPLACEABLE`]: no `HUMAN_MANUAL` is active.
pub const HUMAN_PACKAGE_NOT_ACTIVE: &str = "HUMAN_PACKAGE_NOT_ACTIVE";
/// A cause of [`HUMAN_QUOTE_UNUSABLE`]: no quote.
pub const QUOTE_ABSENT: &str = "QUOTE_ABSENT";
/// A cause of [`HUMAN_QUOTE_UNUSABLE`]: a quote, stale or unhealthy.
pub const QUOTE_UNUSABLE: &str = "QUOTE_UNUSABLE";

/// A cause of [`HUMAN_ORDER_BLOCKED`]: the account's kill switch is engaged.
pub const KILL_ENGAGED: &str = "KILL_ENGAGED";
/// A cause of [`HUMAN_ORDER_BLOCKED`]: the account's kill switch cannot be read (treated as
/// engaged).
pub const KILL_UNREADABLE: &str = "KILL_UNREADABLE";
/// A cause of [`HUMAN_ORDER_BLOCKED`]: the account's new risk is paused.
pub const NEW_RISK_PAUSED: &str = "NEW_RISK_PAUSED";
/// A cause of [`HUMAN_ORDER_BLOCKED`]: the host's clock health refuses new risk (OPS-17).
pub const CLOCK_BLOCKS_NEW_RISK: &str = "CLOCK_BLOCKS_NEW_RISK";
/// A cause of [`HUMAN_ORDER_BLOCKED`]: the host is draining.
pub const DRAINING: &str = "DRAINING";
/// A cause of [`HUMAN_ORDER_BLOCKED`]: an engaged scoped kill of `HUMAN_MANUAL` or of the
/// instrument (`KILL_SCOPE_ENGAGED: <scope>`).
pub const KILL_SCOPE_ENGAGED: &str = "KILL_SCOPE_ENGAGED";
/// A cause of [`HUMAN_ORDER_BLOCKED`]: the account's new risk is not ready this tick (a paper
/// account without usable broker cash or tradable list), `NEW_RISK_NOT_READY: <why>`.
pub const NEW_RISK_NOT_READY: &str = "NEW_RISK_NOT_READY";
/// A cause of [`HUMAN_ORDER_UNPLACEABLE`]: the account's free cash does not cover the order's
/// reservation and fee (`CASH_SHORT: …`).
pub const CASH_SHORT: &str = "CASH_SHORT";

/// Why a person's order is not placed: the resolution's code and what caused it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HumanRefusal {
    /// A registered code ([`HUMAN_ORDER_UNPLACEABLE`], …).
    pub code: &'static str,
    /// What refused, as the resolution's `cause` states it.
    pub cause: String,
}

impl HumanRefusal {
    /// `code` caused by `cause`.
    pub fn new(code: &'static str, cause: impl Into<String>) -> HumanRefusal {
        HumanRefusal {
            code,
            cause: cause.into(),
        }
    }
}

impl core::fmt::Display for HumanRefusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.code, self.cause)
    }
}

fn unplaceable(cause: impl Into<String>) -> HumanRefusal {
    HumanRefusal::new(HUMAN_ORDER_UNPLACEABLE, cause)
}

// ── identity ─────────────────────────────────────────────────────────────────

/// The structural scope of a person's candidate: `CMD-` and the command id, every character a
/// candidate scope does not take (`:`, `@`, whitespace and control characters) replaced by `_`.
/// The handoff keeps the command id as it was; the scope only has to be unique per command.
pub fn command_scope(command_id: &str) -> String {
    let id: String = command_id
        .trim()
        .chars()
        .map(|c| {
            if c == ':' || c == '@' || c.is_whitespace() || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("CMD-{id}")
}

/// The candidate a person's entry opens its lot under:
/// `<instrument>:HUMAN_MANUAL@<version>:CMD-<command>:DAYS:1`.
pub fn candidate_id(
    instrument: &InstrumentId,
    version: &str,
    command_id: &str,
) -> Result<CandidateId, HumanRefusal> {
    CandidateId::new(
        instrument.as_str(),
        HUMAN_MANUAL,
        version,
        &command_scope(command_id),
        Horizon::Days,
        1,
    )
    .map_err(|error| unplaceable(format!("CANDIDATE_ID_REFUSED: {error}")))
}

/// The book a person's lot is kept in (lead 6e decision 2): `MANUAL_LIVE` on a live account,
/// `SHADOW` on a Shadow or paper one (no paper-only book).
pub const fn person_book(mode: ExecutionMode) -> EconomicBook {
    if mode.is_real_money() {
        EconomicBook::ManualLive
    } else {
        EconomicBook::Shadow
    }
}

/// What of `view`'s account refuses a person's new risk on `instrument` — its kill switch
/// (engaged, or unreadable), its pause, its clock, its drain (the planner's gate 2), or an
/// engaged scoped kill of [`HUMAN_MANUAL`] or of the instrument: [`HUMAN_ORDER_BLOCKED`] with the
/// brake as its cause.
pub fn account_block(view: &CapitalView, instrument: &str) -> Option<HumanRefusal> {
    let cause = match view.kill {
        KillView::Engaged => Some(KILL_ENGAGED.to_owned()),
        KillView::Unreadable => Some(KILL_UNREADABLE.to_owned()),
        KillView::Absent | KillView::Clear => None,
    }
    .or_else(|| view.paused.then(|| NEW_RISK_PAUSED.to_owned()))
    .or_else(|| {
        view.clock_blocks_new_risk
            .then(|| CLOCK_BLOCKS_NEW_RISK.to_owned())
    })
    .or_else(|| view.draining.then(|| DRAINING.to_owned()))
    .or_else(|| {
        [
            format!("STRATEGY:{HUMAN_MANUAL}"),
            format!("INSTRUMENT:{instrument}"),
        ]
        .into_iter()
        .find(|scope| view.kill_scopes.contains(scope))
        .map(|scope| format!("{KILL_SCOPE_ENGAGED}: {scope}"))
    })?;
    Some(HumanRefusal::new(HUMAN_ORDER_BLOCKED, cause))
}

/// A person's time in force as the order carries it.
pub const fn time_in_force(tif: stock_runtime::human::HumanTif) -> TimeInForce {
    match tif {
        stock_runtime::human::HumanTif::Day => TimeInForce::Day,
        stock_runtime::human::HumanTif::Opg => TimeInForce::Opg,
        stock_runtime::human::HumanTif::Cls => TimeInForce::Cls,
    }
}

/// The lot a person's entry of `instrument` opens for `account` when decided at
/// `decided_at_ns` (`<account>:lot:<candidate>@<ns>#<account>`) — what a resolution of its
/// handoff names; `<account>:CMD-<command>` when the candidate cannot be named.
pub fn entry_position(
    account: &str,
    instrument: &str,
    version: &str,
    command_id: &str,
    decided_at_ns: i64,
) -> String {
    InstrumentId::new(instrument)
        .ok()
        .and_then(|instrument| candidate_id(&instrument, version, command_id).ok())
        .map_or_else(
            || format!("{account}:{}", command_scope(command_id)),
            |candidate| {
                format!(
                    "{account}:{}#{account}",
                    entry_lot_id(&candidate, decided_at_ns)
                )
            },
        )
}

// ── a market buy's ceiling ───────────────────────────────────────────────────

/// `HUMAN_MANUAL`'s chase cap in parts per million of the reservation: its
/// `execution_requirements.chase_cap_pct` (3.0 → 30 000). An absent, non-numeric or non-positive
/// value, or one past 30 % (the KRX daily band), is no cap a market buy can be bounded by.
pub fn chase_cap_ppm(ir: &NormalizedStrategyIr) -> Result<u32, HumanRefusal> {
    let refuse = |why: &str| unplaceable(format!("CHASE_CAP_UNDECLARED: {why}"));
    let pct = match ir.execution_requirements.body.get("chase_cap_pct") {
        Some(toml::Value::Float(pct)) => *pct,
        Some(toml::Value::Integer(pct)) => {
            f64::from(i32::try_from(*pct).map_err(|_| refuse("chase_cap_pct out of range"))?)
        }
        Some(_) => return Err(refuse("chase_cap_pct is not a number")),
        None => return Err(refuse("execution_requirements.chase_cap_pct is absent")),
    };
    if !pct.is_finite() || pct <= 0.0 || pct > 30.0 {
        return Err(refuse("chase_cap_pct must be above 0 and at most 30"));
    }
    // A percentage with at most four decimals, as a package states one: exact in ppm.
    let ppm = (pct * 10_000.0).round();
    if (ppm / 10_000.0 - pct).abs() > 1e-9 {
        return Err(refuse("chase_cap_pct has more than four decimals"));
    }
    // In (0, 300 000] by the bound above.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(ppm as u32)
}

/// A market buy's ceiling on `market`: `reservation × (1 + cap_ppm / 1 000 000)` at the
/// reservation's scale, rounded down, then floored onto the market's tick grid — never above the
/// cap, never below the reservation (which is on the grid).
pub fn market_ceiling(
    market: MarketId,
    reservation: Price,
    cap_ppm: u32,
) -> Result<Price, HumanRefusal> {
    if reservation.raw() <= 0 {
        return Err(unplaceable("RESERVATION_NOT_POSITIVE"));
    }
    let raised =
        i128::from(reservation.raw()) * i128::from(1_000_000 + u64::from(cap_ppm)) / 1_000_000;
    let raised = i64::try_from(raised).map_err(|_| unplaceable("CEILING_OVERFLOW"))?;
    let raised = Price::new(raised, reservation.scale())
        .map_err(|error| unplaceable(format!("CEILING_REFUSED: {error}")))?;
    let ceiling = round_to_market_tick(market, raised, RoundMode::Down)
        .map_err(|error| unplaceable(format!("CEILING_REFUSED: {error}")))?;
    Ok(if ceiling.raw() < reservation.raw() {
        reservation
    } else {
        ceiling
    })
}

/// `HUMAN_MANUAL`'s chase cap as the registry's active set states it, for a reader without the
/// runner's loaded set (the desk's preview): the active member's registered package, its cap read
/// once per package ([`chase_cap_ppm`]) — a package is recompiled only when the active one
/// changes. No active `HUMAN_MANUAL` is [`HUMAN_PACKAGE_NOT_ACTIVE`].
#[derive(Clone, Debug, Default)]
pub struct ActiveChaseCap {
    held: Option<(String, u32)>,
}

impl ActiveChaseCap {
    /// The cap of the `HUMAN_MANUAL` package active in `conn`'s registry (`runtime.sqlite`,
    /// read-only), compiled under the production context at `now_ns` when it is not the one held.
    pub fn read(&mut self, conn: &Connection, now_ns: i64) -> Result<u32, HumanRefusal> {
        let storage = |error: stock_domain::error::DomainError| {
            unplaceable(format!("REGISTRY_UNREADABLE: {error}"))
        };
        let not_active = || unplaceable(HUMAN_PACKAGE_NOT_ACTIVE);
        let revision = registry::active_revision(conn)
            .map_err(storage)?
            .ok_or_else(not_active)?;
        let member = registry::members_of(conn, revision)
            .map_err(storage)?
            .into_iter()
            .find(|member| {
                member.strategy_id == HUMAN_MANUAL
                    && store::runtime_state_from_code(&member.runtime_state)
                        == Some(RuntimeState::Active)
            })
            .ok_or_else(not_active)?;
        if let Some((package_id, cap)) = &self.held
            && *package_id == member.package_id
        {
            return Ok(*cap);
        }
        let record = registry::package_record(conn, &member.package_id)
            .map_err(storage)?
            .ok_or_else(|| {
                unplaceable("REGISTRY_UNREADABLE: the active package is not recorded")
            })?;
        let ctx = crate::packages::context(now_ns)
            .map_err(|error| unplaceable(format!("REGISTRY_UNREADABLE: {error}")))?;
        let verified = stock_strategy::load_spkg(&record.spkg_pb, &ctx)
            .map_err(|error| unplaceable(format!("REGISTRY_UNREADABLE: {error:?}")))?;
        let cap = chase_cap_ppm(&verified.compiled.frozen.ir)?;
        self.held = Some((member.package_id, cap));
        Ok(cap)
    }
}

// ── the entry a NEW_ENTRY opens ──────────────────────────────────────────────

/// A person's entry as the handoff states it, in the runner's types.
#[derive(Clone, Debug)]
pub struct EntryAsk<'a> {
    /// The command (its handoff's id).
    pub command_id: &'a str,
    /// The instrument.
    pub instrument: &'a InstrumentId,
    /// Shares to buy (whole).
    pub quantity: Qty,
    /// The limit of a `LIMIT` buy; `None` = a market buy.
    pub limit: Option<Price>,
    /// Its time in force.
    pub tif: TimeInForce,
    /// The person's stop line: the lot's `H`.
    pub stop_line: Price,
    /// The popup's second amount confirmation.
    pub confirm_high_value: bool,
    /// The command's expiry: the scenario's.
    pub expires_at_ns: i64,
}

/// What the runner states of the account and the instrument when it places a person's entry.
pub struct EntryTerms<'a> {
    /// The active `HUMAN_MANUAL`.
    pub package: &'a CompiledPackage,
    /// The account.
    pub account: &'a AccountKey,
    /// The market the runner knows the instrument in; `None` = an instrument it does not know.
    pub instrument_market: Option<MarketId>,
    /// The account's mode (its book: [`person_book`]).
    pub mode: ExecutionMode,
    /// The account's fee schedule (the plan's fee budget).
    pub fees: &'a FeeSchedule,
    /// The account's capital revision the plan is decided against.
    pub account_revision: u64,
    /// The account's money scale: the order's prices are on it.
    pub money_scale: u8,
    /// A market buy's reservation: the best ask the gates read, or why there is none
    /// ([`QUOTE_ABSENT`], [`QUOTE_UNUSABLE`]).
    pub ask: Result<Price, &'static str>,
    /// The session's daily price limits, when known.
    pub price_band: Option<PriceBand>,
    /// The decision's root facts (the command's event).
    pub fact_ids: &'a [EventId],
    /// The digest of what the decision read.
    pub read_digest: &'a str,
    /// The decision instant: the ids' and the tape's.
    pub decided_at_ns: i64,
    /// The view's delivery sequence: each item's `source_seq`.
    pub delivery_seq: u64,
}

/// A person's entry, ready for the lot's opening (`ManageRuntime::open_entry`) and the tick
/// commit: the draft, the plan, and the `ORDER_INTENT` link under the draft's PM link.
#[derive(Clone, Debug)]
pub struct HumanEntry {
    /// The draft (candidate, scenario, pin, decision, the three prefix links).
    pub draft: EntryIntentDraft,
    /// The plan: one `LIMIT` `BUY` (`ADD`), the person's book and actor.
    pub plan: ExecutionPlan,
    /// The `ORDER_INTENT` link.
    pub order: TapeLink,
    /// The price the order reserves on: the limit, or the market buy's best ask.
    pub reservation: Price,
    /// A market buy's ceiling (its limit); `None` for a `LIMIT` buy.
    pub ceiling: Option<Price>,
}

/// The entry `ask` opens for `terms`' account, keyed from `seq` (the engine sequence): its draft,
/// plan and order link, and the sequence after them; or why the runner cannot place it. The checks
/// here are the order's own — the account's brakes, its cash and the playbook's zones are the
/// runner's to judge before it asks.
pub fn entry(
    ask: &EntryAsk<'_>,
    terms: &EntryTerms<'_>,
    seq: u64,
) -> Result<(HumanEntry, u64), HumanRefusal> {
    let ir = &terms.package.frozen.ir;
    let market = terms.account.market();
    if terms.instrument_market != Some(market) {
        return Err(unplaceable(format!(
            "INSTRUMENT_NOT_OF_ACCOUNT: {} is not of the account's market {}",
            ask.instrument.as_str(),
            market.code()
        )));
    }
    match (ask.tif, market) {
        (TimeInForce::Day, _) | (TimeInForce::Opg, MarketId::Kr) => {}
        (TimeInForce::Cls, MarketId::Us) if ask.limit.is_some() => {}
        (tif, _) => {
            return Err(unplaceable(format!(
                "TIF_NOT_FOR_MARKET: {} on {}",
                tif.code(),
                market.code()
            )));
        }
    }
    let (limit, reservation, ceiling) = match ask.limit {
        Some(limit) => (limit, limit, None),
        None => {
            let best_ask = terms
                .ask
                .map_err(|cause| HumanRefusal::new(HUMAN_QUOTE_UNUSABLE, cause))?;
            let ceiling = market_ceiling(market, best_ask, chase_cap_ppm(ir)?)?;
            (ceiling, best_ask, Some(ceiling))
        }
    };
    if limit.scale() != terms.money_scale || ask.stop_line.scale() != limit.scale() {
        return Err(unplaceable(format!(
            "PRICE_SCALE: the order's prices are at scale {} and {}, the account's money at {}",
            limit.scale(),
            ask.stop_line.scale(),
            terms.money_scale
        )));
    }
    if ask.stop_line.raw() >= reservation.raw() {
        return Err(unplaceable(format!(
            "STOP_NOT_BELOW_ENTRY: the stop line {} is not below {}",
            ask.stop_line.raw(),
            reservation.raw()
        )));
    }
    if ask.quantity.scale() != 0 || ask.quantity.raw() <= 0 {
        return Err(unplaceable("QUANTITY: whole shares above zero"));
    }
    let version = ir.identity.version.as_str();
    let candidate = candidate_id(ask.instrument, version, ask.command_id)?;
    let coordinates = ScenarioCoordinates::new(
        limit,
        Some(ask.stop_line),
        None,
        "HUMAN_ORDER".to_owned(),
        ask.expires_at_ns,
    )
    .map_err(|error| unplaceable(format!("SCENARIO_REFUSED: {error}")))?;
    let scenario = ScenarioEnvelope::new(
        format!("human:{}", command_scope(ask.command_id)),
        1,
        candidate.clone(),
        Horizon::Days,
        String::new(),
        Vec::new(),
        coordinates,
        ir.scenario
            .invalidation
            .iter()
            .map(|clause| Invalidation {
                kind: clause.kind,
                spec: clause.spec.clone(),
            })
            .collect(),
        ir.scenario.policy_version.clone(),
        Vec::new(),
    )
    .map_err(|error| unplaceable(format!("SCENARIO_REFUSED: {error}")))?;
    let source = DraftSource {
        strategy_id: ir.identity.strategy_id.as_str(),
        version,
        package_hash: terms.package.package_hash.as_str(),
        position_policy_version: ir.position_policy.version.as_str(),
        abi: &terms.package.abi,
        fact_ids: terms.fact_ids,
        read_digest: terms.read_digest,
        decided_at_ns: terms.decided_at_ns,
        delivery_seq: terms.delivery_seq,
    };
    let (draft, mut cursor) = draft_from(&candidate, &scenario, &source, seq)
        .map_err(|failure| unplaceable(format!("DRAFT_REFUSED: {failure:?}")))?;
    let suffix = format!("#{}", terms.account.account_id());
    let intent_id = format!(
        "{}{suffix}",
        entry_intent_id(&candidate, terms.decided_at_ns)
    );
    let lot_id = format!("{}{suffix}", entry_lot_id(&candidate, terms.decided_at_ns));
    let qty = i128::from(ask.quantity.raw());
    let notional = i128::from(limit.raw()) * qty;
    let fee = fee_budget(notional, qty, terms.fees);
    let fee_budget = Money::new(
        i64::try_from(fee).map_err(|_| unplaceable("FEE_OVERFLOW"))?,
        limit.scale(),
    )
    .map_err(|error| unplaceable(format!("FEE_REFUSED: {error}")))?;
    let parent = draft
        .links
        .last()
        .map(|link| link.link_id.clone())
        .ok_or_else(|| unplaceable("DRAFT_REFUSED: no PM link"))?;
    let fingerprint = draft
        .links
        .last()
        .map(|link| link.item.semantic_fingerprint().to_owned())
        .unwrap_or_default();
    cursor = cursor
        .checked_add(1)
        .ok_or_else(|| unplaceable("SEQ_EXHAUSTED"))?;
    let mut numbers = vec![
        number("qty", qty, 0)?,
        number("limit", i128::from(limit.raw()), limit.scale())?,
        number("fee_budget", fee, limit.scale())?,
        number(
            "reservation",
            i128::from(reservation.raw()),
            reservation.scale(),
        )?,
        number(
            "stop_line",
            i128::from(ask.stop_line.raw()),
            ask.stop_line.scale(),
        )?,
    ];
    if ceiling.is_some() {
        numbers.push(number("chase_cap_ppm", i128::from(chase_cap_ppm(ir)?), 0)?);
    }
    let ordering = stock_domain::time::OrderingKey {
        engine_delivery_seq: cursor,
        priority_class: EventPayloadKind::Execution.priority_class().as_u8(),
        source_seq: terms.delivery_seq,
        stable_id: intent_id.clone(),
    };
    let item = StepItem::new(
        StepKind::OrderIntent,
        intent_id.as_str(),
        fingerprint,
        ordering,
        numbers,
    )
    .map_err(|error| unplaceable(format!("TAPE_REFUSED: {error}")))?;
    let order = TapeLink::new(Some(parent), Vec::new(), item);
    let mut intent = StrategyIntent::new(
        IntentId::new(intent_id.clone()).map_err(|error| unplaceable(error.to_string()))?,
        StrategyId::new(draft.pin.management_owner_strategy())
            .map_err(|error| unplaceable(error.to_string()))?,
        draft.pin.clone(),
        Some(LotId::new(lot_id).map_err(|error| unplaceable(error.to_string()))?),
        terms.account.clone(),
        ask.instrument.clone(),
        Side::Buy,
        ask.quantity,
        Some(limit),
        order.item.ordering().clone(),
    )
    .map_err(|error| unplaceable(error.to_string()))?
    .with_provenance(ActionProvenance {
        book: person_book(terms.mode),
        actor: ActionActor::Human,
    });
    if ask.confirm_high_value {
        intent = intent.with_high_value_confirmed();
    }
    let plan = ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: terms.account_revision,
        expected_position_revision: 0,
        purpose: Purpose::Add,
        tif: ask.tif,
        reservation_price: limit,
        fee_budget,
        decision: draft.decision.clone(),
        price_band: terms.price_band,
        session: Default::default(),
    };
    plan.order()
        .map_err(|error| unplaceable(format!("ORDER_REFUSED: {error}")))?;
    Ok((
        HumanEntry {
            draft,
            plan,
            order,
            reservation,
            ceiling,
        },
        cursor,
    ))
}

fn number(label: &str, raw: i128, scale: u8) -> Result<NumericObservation, HumanRefusal> {
    NumericObservation::new(label, raw, scale)
        .map_err(|error| unplaceable(format!("TAPE_REFUSED: {error}")))
}
