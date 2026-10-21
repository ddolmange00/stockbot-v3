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
//! onto the market's tick grid so it never passes the cap ([`market_ceiling`]), and at most the
//! session's upper limit where the market has one (KR 상한가, [`market_ceiling_under`], audit #4
//! L7 — the automatic entries' clamp, so preflight never refuses an issued order for it): the cap is
//! `HUMAN_MANUAL`'s `execution_requirements.chase_cap_pct` ([`chase_cap_ppm`]), the reservation the
//! best ask the runner's gates read at the tick that issues it. The lot's 1R is frozen on the
//! ceiling, so committed risk never passes it whatever the fill (`RiskBudgetFixed`); the per-share R
//! breakeven, trail and the MFE read stays the fill's (`managed_risk`). What a move past the
//! ceiling leaves rests there, a working order the person can cancel or correct. The desk's
//! preview computes the same ceiling from the same package ([`ActiveChaseCap`]).
//!
//! # A person's playbook (lead 6e X3)
//!
//! A person may run their lot by `PB_PULL` or `PB_BRK` (the popup's choice; the system never
//! infers one). Its `X` is the low of the zone the runner's view states of the instrument
//! ([`playbook_band`]: the `STRUCTURE.CONFLUENCE` band holding the price, else the support below
//! it), floored onto the tick grid ([`playbook_x`]) and frozen on the scenario as its structure
//! floor — above the stop line, below the entry `E`. The runner states each instrument's zone to
//! the host every tick (`HostService::state_playbook_bands`), so a `NEW_ENTRY` whose instrument has
//! none, or whose `X` is not above the stop line, is refused at evaluate; the runner judges again
//! when it places it. The lot is granted that playbook's PM variant, zone machine and core
//! invalidation by its own choice, never by its package (`manage::lot_rule`): a PB-BRK lot's
//! breakout pivot is `E`, and so is its core invalidation's level.

use std::sync::Arc;

use rusqlite::Connection;
use stock_data::tick::{is_tick_aligned, round_to_market_tick};
use stock_domain::candidate::CandidateId;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_domain::scenario::{Horizon, Invalidation, ScenarioCoordinates, ScenarioEnvelope};
use stock_domain::sqlite::registry;
use stock_execution::{
    AccountKey, FeeSchedule, IntentId, LotId, PriceBand, StrategyId, StrategyIntent, TimeInForce,
};
use stock_position::{Purpose, RungKind, Side};
use stock_runtime::event::{EventId, EventPayloadKind};
use stock_runtime::human::{HumanLine, HumanPlaybook};
use stock_runtime::tape::{NumericObservation, StepItem, StepKind, TapeLink};
use stock_strategy::ir::{CompiledPackage, NormalizedStrategyIr, RuntimeState};
use stock_strategy::playbook::Playbook;
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::registry::store;
use stock_strategy::runner_facts::{PlaybookZone, RunnerConfluenceDoc};
use stock_stream::facts::NormalizedFact;

use super::manage::{LadderOrigin, PlannedRung, StarterPlan, TicketLine, TicketLines};
use super::plan::{entry_intent_id, entry_lot_id, fee_budget};
use super::scan::{DraftSource, EntryIntentDraft, draft_from};
use super::truth::TruthView;
use crate::execution::{CapitalView, ExecutionPlan, KillView};

/// The package of every lot a person opens (the domain's one spelling).
pub const HUMAN_MANUAL: &str = stock_domain::package::HUMAN_MANUAL_STRATEGY_ID;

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
/// `REFUSED`: a person's buy of a held pair — an `ADD`, a second `NEW_ENTRY`, an entry's remainder
/// — at or under a held lot's stop, the line that invalidates it (`AGENTS.md` §2, owner 10-15;
/// cause = the price and the stop). Below the average above the stop is theirs to choose.
pub const BELOW_INVALIDATION: &str = "BELOW_INVALIDATION";
/// `APPLIED`: a person's stop raise moved the lot's stop (cause = `<from>-><to>`, lead 6e 10-15).
pub const HUMAN_STOP_RAISED: &str = "HUMAN_STOP_RAISED";
/// `APPLIED`: a person's `TP_LINE`, or correction of their take-profit's touch order, set or moved
/// its line (cause = `<from>-><to>`, `-` for none; §9-3, audit #5 HIGH-2); a touch order at the
/// old line is withdrawn as management's own step and the new line is watched.
pub const HUMAN_TP_MOVED: &str = "HUMAN_TP_MOVED";
/// `APPLIED`: a person's `TP_LINE` without a line retired their take-profit (cause = `<from>->-`;
/// §9-3, audit #5 HIGH-2): nothing is watched any more, a touch order at it is withdrawn.
pub const TP_RETIRED: &str = "TP_RETIRED";
/// `REFUSED`: a person's `TP_LINE` left the lot's take-profit as it was (cause = `<CODE>:
/// <detail>` — `TP_UNCHANGED`, `TP_NONE`, `TP_OFF_TICK`, `PRICE_SCALE`, `LOT_UNKNOWN`,
/// `LOT_CLOSED`, …).
pub const HUMAN_TP_REFUSED: &str = "HUMAN_TP_REFUSED";
/// `REFUSED`: a person's stop raise left the lot's stop as it was (cause = `<CODE>: <detail>` —
/// `STOP_NOT_ABOVE` (raise-only), `LOT_UNKNOWN`, `LOT_NOT_OPEN`, …).
pub const HUMAN_STOP_REFUSED: &str = "HUMAN_STOP_REFUSED";
/// `REFUSED`: a cancel's or a correction's order is not the runner's to act on (§9-3 U8): it ended
/// before the runner acted (cause = its state, bare: `FILLED`, `CANCELLED`, `REJECTED`), it ended
/// before a correction's cancel went (`CANCELLED: …`), the system already withdraws it
/// (`<CANCEL_REASON>: the system withdraws the order` — a correction never puts back what the
/// system pulled), another person's command cancels or corrects it (`CANCEL_PENDING: …`), or no
/// record holds it (`ORDER_UNKNOWN: …`).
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
/// account without usable broker cash or tradable list), or the instrument's broker truth is not
/// `MATCHED` and valid at it (`NEW_RISK_NOT_READY: TRUTH_MISSING: …` — `TRUTH_LAPSED`,
/// `TRUTH_DIVERGED`, `TRUTH_RECOVERING`, `TRUTH_UNREADABLE`, the planner's words; audit #4
/// HIGH-1), `NEW_RISK_NOT_READY: <why>`. It clears by itself: the runner waits on it.
pub const NEW_RISK_NOT_READY: &str = "NEW_RISK_NOT_READY";
/// A cause of [`HUMAN_ORDER_UNPLACEABLE`]: the account's free cash does not cover the order's
/// reservation and fee (`CASH_SHORT: …`).
pub const CASH_SHORT: &str = "CASH_SHORT";
/// A cause of [`HUMAN_ORDER_UNPLACEABLE`]: the account's execution link took no frame for the
/// entry, which waited on it to its TTL (`OUTBOX_BACKPRESSURE: …`, lead 6e 10-15).
pub const OUTBOX_BACKPRESSURE: &str = "OUTBOX_BACKPRESSURE";
/// A cause of [`HUMAN_ORDER_UNPLACEABLE`]: a person's playbook's `X` is not below the entry `E`
/// (`PLAYBOOK_X_NOT_BELOW_ENTRY: …`).
pub const PLAYBOOK_X_NOT_BELOW_ENTRY: &str = "PLAYBOOK_X_NOT_BELOW_ENTRY";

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
/// (engaged, or unreadable), its pause, its drain (the planner's gate 2), an engaged scoped kill
/// of [`HUMAN_MANUAL`] or of the instrument, and last its clock: [`HUMAN_ORDER_BLOCKED`] with the
/// brake as its cause. The clock is the one brake that clears by itself, so it is named only
/// when no brake a person must lift holds too (the runner waits on it, lead 6e 10-15).
pub fn account_block(view: &CapitalView, instrument: &str) -> Option<HumanRefusal> {
    let cause = match view.kill {
        KillView::Engaged => Some(KILL_ENGAGED.to_owned()),
        KillView::Unreadable => Some(KILL_UNREADABLE.to_owned()),
        KillView::Absent | KillView::Clear => None,
    }
    // A pause is the account's automatic entries' OFF (owner 2026-10-21: one 자동매매 ON/OFF per
    // account): a person's own order still goes.
    .or_else(|| view.draining.then(|| DRAINING.to_owned()))
    .or_else(|| {
        [
            format!("STRATEGY:{HUMAN_MANUAL}"),
            format!("INSTRUMENT:{instrument}"),
        ]
        .into_iter()
        .find(|scope| view.kill_scopes.contains(scope))
        .map(|scope| format!("{KILL_SCOPE_ENGAGED}: {scope}"))
    })
    .or_else(|| {
        view.clock_blocks_new_risk
            .then(|| CLOCK_BLOCKS_NEW_RISK.to_owned())
    })?;
    Some(HumanRefusal::new(HUMAN_ORDER_BLOCKED, cause))
}

/// The lot a person's entry intent opens (§9-3 U8: a correction's replacement of an entry is a new
/// lot): `buy:<candidate>@<ns>#<account>` → `lot:<candidate>@<ns>#<account>` — the planner's pair
/// ([`super::plan::entry_intent_id`], [`super::plan::entry_lot_id`]). Its position is
/// `<account>:<lot>`. `None` for an id that is no entry's.
pub fn lot_of_entry_intent(intent_id: &str) -> Option<String> {
    intent_id
        .strip_prefix("buy:")
        .map(|rest| format!("lot:{rest}"))
}

/// The time in force a person's order is placed with, as their command states one; `None` for
/// one no person's order takes (`IOC`, `FOK`).
pub const fn human_tif(tif: TimeInForce) -> Option<stock_runtime::human::HumanTif> {
    match tif {
        TimeInForce::Day => Some(stock_runtime::human::HumanTif::Day),
        TimeInForce::Opg => Some(stock_runtime::human::HumanTif::Opg),
        TimeInForce::Cls => Some(stock_runtime::human::HumanTif::Cls),
        TimeInForce::Ioc | TimeInForce::Fok => None,
    }
}

/// A person's time in force as the order carries it.
pub const fn time_in_force(tif: stock_runtime::human::HumanTif) -> TimeInForce {
    match tif {
        stock_runtime::human::HumanTif::Day => TimeInForce::Day,
        stock_runtime::human::HumanTif::Opg => TimeInForce::Opg,
        stock_runtime::human::HumanTif::Cls => TimeInForce::Cls,
    }
}

/// Whether a person's buy may go for `tif` on `market` (§9-3): `DAY` everywhere, `OPG` on KR, `CLS`
/// on US for a `LIMIT` (`limited`) buy; any other is unplaceable, `TIF_NOT_FOR_MARKET`.
pub fn order_tif(tif: TimeInForce, market: MarketId, limited: bool) -> Result<(), HumanRefusal> {
    match (tif, market) {
        (TimeInForce::Day, _) | (TimeInForce::Opg, MarketId::Kr) => Ok(()),
        (TimeInForce::Cls, MarketId::Us) if limited => Ok(()),
        (tif, _) => Err(unplaceable(format!(
            "TIF_NOT_FOR_MARKET: {} on {}",
            tif.code(),
            market.code()
        ))),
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

/// [`market_ceiling`] at most `upper`, the session's upper limit (KR 상한가; audit #4 L7, lead 6e
/// 10-15) — `stock_data::order_price::marketable_buy_limit`'s clamp, the automatic entries': a buy
/// above it is refused by preflight (check 10), so the ceiling stops there, floored onto the tick
/// grid. `None` (a US instrument, or KR limits not known) clamps nothing, as the planner does. An
/// ask above the upper limit is no price a buy can take: `ASK_ABOVE_UPPER_LIMIT`.
pub fn market_ceiling_under(
    market: MarketId,
    reservation: Price,
    cap_ppm: u32,
    upper: Option<Price>,
) -> Result<Price, HumanRefusal> {
    let ceiling = market_ceiling(market, reservation, cap_ppm)?;
    let Some(upper) = upper else {
        return Ok(ceiling);
    };
    let upper = upper
        .normalize_to(reservation.scale())
        .map_err(|error| unplaceable(format!("CEILING_REFUSED: {error}")))?;
    if reservation.raw() > upper.raw() {
        return Err(unplaceable(format!(
            "ASK_ABOVE_UPPER_LIMIT: the ask {} is above the session's upper limit {}",
            reservation.raw(),
            upper.raw()
        )));
    }
    if ceiling.raw() <= upper.raw() {
        return Ok(ceiling);
    }
    let clamped = round_to_market_tick(market, upper, RoundMode::Down)
        .map_err(|error| unplaceable(format!("CEILING_REFUSED: {error}")))?;
    Ok(if clamped.raw() < reservation.raw() {
        reservation
    } else {
        clamped
    })
}

/// A person's `LIMIT` buy inside the session's daily limits (lead 6e 10-15, the audit #4 L7
/// symptom for a `LIMIT`): above the upper limit (상한가) it is `LIMIT_ABOVE_UPPER_LIMIT`, below
/// the lower (하한가) `LIMIT_BELOW_LOWER_LIMIT` — preflight's check 10, stated before the order
/// is issued rather than burned on it. `None` (a US instrument, or KR limits not known) leaves it
/// to preflight.
pub fn limit_in_band(limit: Price, band: Option<PriceBand>) -> Result<(), HumanRefusal> {
    let Some(band) = band else {
        return Ok(());
    };
    let at = |price: Price| {
        price
            .normalize_to(limit.scale())
            .map_err(|error| unplaceable(format!("PRICE_SCALE: {error}")))
    };
    let (upper, lower) = (at(band.upper)?, at(band.lower)?);
    if limit.raw() > upper.raw() {
        return Err(unplaceable(format!(
            "LIMIT_ABOVE_UPPER_LIMIT: the limit {} is above the session's upper limit {}",
            limit.raw(),
            upper.raw()
        )));
    }
    if limit.raw() < lower.raw() {
        return Err(unplaceable(format!(
            "LIMIT_BELOW_LOWER_LIMIT: the limit {} is below the session's lower limit {}",
            limit.raw(),
            lower.raw()
        )));
    }
    Ok(())
}

/// The `HUMAN_MANUAL` package active in a registry, for a reader without the runner's loaded set
/// (the desk's preview — its chase cap and its 1R both read through this one accessor, lead T2.6
/// follow-up decision ③): the active member's registered package, verified and compiled under the
/// production context once per package — recompiled only when the active one changes. No active
/// `HUMAN_MANUAL` is [`HUMAN_PACKAGE_NOT_ACTIVE`]; a registry or package that does not read is
/// `REGISTRY_UNREADABLE: …` (both [`HUMAN_ORDER_UNPLACEABLE`]).
#[derive(Clone, Debug, Default)]
pub struct ActiveHumanPackage {
    held: Option<(String, Arc<NormalizedStrategyIr>)>,
}

impl ActiveHumanPackage {
    /// The IR of the `HUMAN_MANUAL` package active in `conn`'s registry (`runtime.sqlite`,
    /// read-only), compiled under the production context at `now_ns` when it is not the one held.
    pub fn read(
        &mut self,
        conn: &Connection,
        now_ns: i64,
    ) -> Result<Arc<NormalizedStrategyIr>, HumanRefusal> {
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
        if let Some((package_id, ir)) = &self.held
            && *package_id == member.package_id
        {
            return Ok(Arc::clone(ir));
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
        let ir = Arc::new(verified.compiled.frozen.ir);
        self.held = Some((member.package_id, Arc::clone(&ir)));
        Ok(ir)
    }
}

/// `HUMAN_MANUAL`'s chase cap as the registry's active set states it ([`ActiveHumanPackage`] —
/// the package read once per package, [`chase_cap_ppm`] of its IR). No active `HUMAN_MANUAL` is
/// [`HUMAN_PACKAGE_NOT_ACTIVE`].
#[derive(Clone, Debug, Default)]
pub struct ActiveChaseCap {
    package: ActiveHumanPackage,
}

impl ActiveChaseCap {
    /// The cap of the `HUMAN_MANUAL` package active in `conn`'s registry (`runtime.sqlite`,
    /// read-only), compiled under the production context at `now_ns` when it is not the one held.
    pub fn read(&mut self, conn: &Connection, now_ns: i64) -> Result<u32, HumanRefusal> {
        let ir = self.package.read(conn, now_ns)?;
        chase_cap_ppm(&ir)
    }
}

// ── a person's playbook ──────────────────────────────────────────────────────

/// The capability a person's playbook zone is read from.
const CONFLUENCE: &str = "STRUCTURE.CONFLUENCE";

/// The playbook a person chose, as the strategy layer names it.
pub const fn strategy_playbook(playbook: HumanPlaybook) -> Playbook {
    match playbook {
        HumanPlaybook::Pull => Playbook::Pull,
        HumanPlaybook::Brk => Playbook::Brk,
    }
}

/// The zone a person's playbook runs on at an instrument (§9-3 X3), as a view stated it: the
/// `STRUCTURE.CONFLUENCE` band holding the price, else the nearest support band below it, in the
/// fact's own prices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybookBand {
    /// The instrument's market: its tick grid.
    pub market: MarketId,
    /// The band's low: `X` before the tick grid.
    pub lo: Price,
    /// The band's high.
    pub hi: Price,
    /// The band holds the price (`in_*`); `false` = the support below it (`sup1_*`).
    pub holds_price: bool,
    /// The fact's event instant (the daily close it was restated at).
    pub observed_at_ns: i64,
}

/// What `view` states of the zone a person's playbook runs on at its instrument: `Some(Some(_))` —
/// its `STRUCTURE.CONFLUENCE` fact, `HEALTHY` (the capability's quality, as the planner reads
/// it), states the band holding the price (`in_lo`, `in_hi`), else the nearest support below it
/// (`sup1_lo`, `sup1_hi`), its low positive; `Some(None)` — the fact is below `HEALTHY` or states
/// neither: no actionable zone; `None` — the view carries no such fact and states nothing of it.
pub fn playbook_band(view: &TruthView) -> Option<Option<PlaybookBand>> {
    let id = CapabilityId(CONFLUENCE.to_owned());
    let fact = view.facts.get(&id)?;
    let healthy = view
        .capabilities
        .get(&id)
        .is_some_and(|state| state.quality == Quality::Healthy);
    Some(healthy.then(|| band_of_fact(fact)).flatten())
}

/// The zone a `STRUCTURE.CONFLUENCE` `fact` states, whatever its quality (the caller judges it):
/// the band holding the price (`in_lo`, `in_hi`), else the nearest support below it (`sup1_lo`,
/// `sup1_hi`), its low positive; `None` when it states neither. The one rule of the runner's read
/// ([`playbook_band`]) and of the zone it publishes for the desk
/// (`runner_facts::confluence_doc`, [`playbook_band_of`]).
pub fn band_of_fact(fact: &NormalizedFact) -> Option<PlaybookBand> {
    let band = |prefix: &str| {
        let lo = fact.values.get(&format!("{prefix}_lo")).copied()?;
        let hi = fact.values.get(&format!("{prefix}_hi")).copied()?;
        (lo.raw() > 0).then_some((lo, hi))
    };
    let (lo, hi, holds_price) = match (band("in"), band("sup1")) {
        (Some((lo, hi)), _) => (lo, hi, true),
        (None, Some((lo, hi))) => (lo, hi, false),
        (None, None) => return None,
    };
    Some(PlaybookBand {
        market: fact.market,
        lo,
        hi,
        holds_price,
        observed_at_ns: fact.occurred_at_ns,
    })
}

/// The zone the runner published for `doc`'s instrument, as the runner reads it — for a reader
/// out of the runner's process (the desk's order preview, 84): `doc.playbook_zone` when the fact
/// was `HEALTHY`, `None` otherwise or when it states no band. With [`playbook_x`] it gives the
/// `X` the runner would draw — an estimate: the runner judges again on its own view when it
/// places the order.
pub fn playbook_band_of(doc: &RunnerConfluenceDoc) -> Option<PlaybookBand> {
    if doc.quality != Quality::Healthy.code() {
        return None;
    }
    let PlaybookZone {
        lo,
        hi,
        holds_price,
    } = doc.playbook_zone?;
    Some(PlaybookBand {
        market: MarketId::from_code(&doc.market).ok()?,
        lo,
        hi,
        holds_price,
        observed_at_ns: doc.occurred_at_ns,
    })
}

/// The document's [`PlaybookZone`] of `band` (`runner_facts::confluence_doc`).
pub const fn playbook_zone(band: &PlaybookBand) -> PlaybookZone {
    PlaybookZone {
        lo: band.lo,
        hi: band.hi,
        holds_price: band.holds_price,
    }
}

/// A person's playbook's `X` at `instrument` (§9-3 X3): `band`'s low floored onto its market's
/// tick grid, at the band's own scale. No band is [`HUMAN_PLAYBOOK_ZONES_UNREAD`]; an `X` not
/// above `stop_line` — compared at the finer of the two scales, as
/// `ScenarioCoordinates::with_structure_floor` does — is [`HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP`].
/// Whether it is below the entry is [`entry`]'s to judge: an evaluate knows no market buy's
/// ceiling.
pub fn playbook_x(
    band: Option<&PlaybookBand>,
    playbook: HumanPlaybook,
    instrument: &str,
    stop_line: Price,
) -> Result<Price, HumanRefusal> {
    let code = playbook.code();
    let band = band.ok_or_else(|| {
        HumanRefusal::new(
            HUMAN_PLAYBOOK_ZONES_UNREAD,
            format!(
                "{code}: the runner's view states no actionable {CONFLUENCE} band of {instrument}"
            ),
        )
    })?;
    let x = round_to_market_tick(band.market, band.lo, RoundMode::Down)
        .map_err(|error| unplaceable(format!("PLAYBOOK_X_REFUSED: {error}")))?;
    let scale = x.scale().max(stop_line.scale());
    let (Ok(at_x), Ok(at_stop)) = (x.normalize_to(scale), stop_line.normalize_to(scale)) else {
        return Err(unplaceable(
            "PLAYBOOK_X_REFUSED: X and the stop line share no scale",
        ));
    };
    if at_x.raw() <= at_stop.raw() {
        return Err(HumanRefusal::new(
            HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP,
            format!(
                "{code}: X {} (the low of the {} band, on the tick grid) is not above the stop \
                 line {}",
                decimal(x),
                if band.holds_price { "in" } else { "sup1" },
                decimal(stop_line)
            ),
        ));
    }
    Ok(x)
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
    /// The person's take-profit line (`HUMAN_TP`, §9-3 U9); `None` = none.
    pub tp_line: Option<Price>,
    /// The ticket's legs after the first (owner ticket design 2026-10-19): the lot's planned
    /// rungs, each a `LIMIT` `BUY` of its shares at its price.
    pub legs: &'a [HumanLine],
    /// Every stop line, highest first, the lowest [`EntryAsk::stop_line`]; empty = that one line
    /// for every share.
    pub stop_lines: &'a [HumanLine],
    /// The take-profit lines, lowest first; empty = [`EntryAsk::tp_line`] for every share, or
    /// none.
    pub tp_lines: &'a [HumanLine],
    /// The close-confirmed invalidation line; `None` = none.
    pub invalidation: Option<Price>,
    /// The playbook the person chose; `None` = the non-playbook management.
    pub playbook: Option<HumanPlaybook>,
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
    /// The market the runner knows the instrument in — its views', else the deployment's
    /// declared instruments'; `None` = an instrument it does not know.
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
    /// The zone the runner states of the instrument ([`playbook_band`]), read by a playbook
    /// entry alone.
    pub band: Option<&'a PlaybookBand>,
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
    /// The playbook the person chose: the lot's (`EntryOpening::playbook`).
    pub playbook: Option<Playbook>,
    /// The person's take-profit line: the lot's (`EntryOpening::take_profit`).
    pub take_profit: Option<Price>,
    /// The ticket's legs after the first as the lot's plan (`EntryOpening::starter`, owner
    /// ticket design 2026-10-19): the 1R of every leg filled and stopped at the lowest stop
    /// line, the legs `PLANNED` ladder rungs of the person's shares ([`LadderOrigin::Person`]);
    /// `None` for an order alone.
    pub starter: Option<StarterPlan>,
    /// The ticket's lines and legs as the lot keeps them (`EntryOpening::ticket`); `None` for a
    /// single-line entry with no legs and no invalidation line.
    pub ticket: Option<TicketLines>,
}

/// The entry `ask` opens for `terms`' account, keyed from `seq` (the engine sequence): its draft,
/// plan and order link, and the sequence after them; or why the runner cannot place it. The checks
/// here are the order's own, and a playbook's `X` from the zone the runner read ([`playbook_x`],
/// below the entry `E`) — the account's brakes and its cash are the runner's to judge before it
/// asks.
pub fn entry(
    ask: &EntryAsk<'_>,
    terms: &EntryTerms<'_>,
    seq: u64,
) -> Result<(HumanEntry, u64), HumanRefusal> {
    let ir = &terms.package.frozen.ir;
    let market = terms.account.market();
    match terms.instrument_market {
        Some(of) if of == market => {}
        Some(of) => {
            return Err(unplaceable(format!(
                "INSTRUMENT_NOT_OF_ACCOUNT: {} is of {}, the account's market is {}",
                ask.instrument.as_str(),
                of.code(),
                market.code()
            )));
        }
        None => {
            return Err(unplaceable(format!(
                "INSTRUMENT_UNKNOWN: no view and no declared instrument places {}",
                ask.instrument.as_str()
            )));
        }
    }
    order_tif(ask.tif, market, ask.limit.is_some())?;
    let (limit, reservation, ceiling) = match ask.limit {
        Some(limit) => (limit, limit, None),
        None => {
            let best_ask = terms
                .ask
                .map_err(|cause| HumanRefusal::new(HUMAN_QUOTE_UNUSABLE, cause))?;
            let ceiling = market_ceiling_under(
                market,
                best_ask,
                chase_cap_ppm(ir)?,
                terms.price_band.map(|band| band.upper),
            )?;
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
    // A person's own limit inside the session's daily limits (a market buy's ceiling is clamped).
    if ask.limit.is_some() {
        limit_in_band(limit, terms.price_band)?;
    }
    // The person's take-profit line (§9-3 U9): above the most the lot pays (its limit, a market
    // buy's ceiling), on the market's tick grid at the order's scale — a resting `LIMIT` sell of
    // the lot once it holds shares, which the venue would refuse off the grid.
    if let Some(tp) = ask.tp_line {
        if tp.scale() != limit.scale() {
            return Err(unplaceable(format!(
                "PRICE_SCALE: the take-profit line is at scale {}, the order's prices at {}",
                tp.scale(),
                limit.scale()
            )));
        }
        if tp.raw() <= limit.raw() {
            return Err(unplaceable(format!(
                "TP_NOT_ABOVE_ENTRY: the take-profit line {} is not above the order's limit {}",
                decimal(tp),
                decimal(limit)
            )));
        }
        if !is_tick_aligned(market, tp)
            .map_err(|error| unplaceable(format!("TP_REFUSED: {error}")))?
        {
            return Err(unplaceable(format!(
                "TP_OFF_TICK: the take-profit line {} is off the {} tick grid",
                decimal(tp),
                market.code()
            )));
        }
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
    // §9-3 X3: a playbook's `X` on the account's money scale, below `E` — the lot keeps a
    // structure floor only below the price it pays (`manage::open_lot`).
    let x = match ask.playbook {
        Some(playbook) => {
            let x = playbook_x(terms.band, playbook, ask.instrument.as_str(), ask.stop_line)?;
            let x = x.normalize_to(limit.scale()).map_err(|_| {
                unplaceable(format!(
                    "PRICE_SCALE: the playbook's X {} is finer than the account's money scale {}",
                    decimal(x),
                    limit.scale()
                ))
            })?;
            if x.raw() >= limit.raw() {
                return Err(unplaceable(format!(
                    "{PLAYBOOK_X_NOT_BELOW_ENTRY}: {}: X {} is not below the entry {}",
                    playbook.code(),
                    decimal(x),
                    decimal(limit)
                )));
            }
            Some(x)
        }
        None => None,
    };
    let (starter, ticket) = ticket_of(ask, terms, market, limit)?;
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
    let coordinates = match x {
        Some(x) => coordinates
            .with_structure_floor(x)
            .map_err(|error| unplaceable(format!("SCENARIO_REFUSED: {error}")))?,
        None => coordinates,
    };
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
    if let Some(x) = x {
        numbers.push(number("playbook_x", i128::from(x.raw()), x.scale())?);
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
            playbook: ask.playbook.map(strategy_playbook),
            take_profit: ask.tp_line,
            starter,
            ticket,
        },
        cursor,
    ))
}

/// A ticket's legs and lines as the runner places them (owner ticket design 2026-10-19, lead
/// 10-19): each later leg a resting `LIMIT` at the order's price scale, on the market's tick grid
/// inside the session's limits, strictly below the leg before it; every leg above the highest
/// stop line ([`BELOW_INVALIDATION`], `AGENTS.md` §2's line), the lowest line the lot's stop; the
/// take-profit lines on the grid above the first leg; the invalidation line below the first leg
/// and above the lowest stop line; one stop line for a playbook lot. The plan's 1R is every leg
/// filled at its price and stopped at the lowest line (`RiskBudgetFixed`); the legs are the lot's
/// planned rungs of the person's shares. `(None, None)` for an order alone on one line.
fn ticket_of(
    ask: &EntryAsk<'_>,
    terms: &EntryTerms<'_>,
    market: MarketId,
    limit: Price,
) -> Result<(Option<StarterPlan>, Option<TicketLines>), HumanRefusal> {
    let scale = limit.scale();
    let on_grid = |price: Price, what: &str| -> Result<(), HumanRefusal> {
        if price.scale() != scale {
            return Err(unplaceable(format!(
                "PRICE_SCALE: the {what} {} is at scale {}, the order's prices at {scale}",
                decimal(price),
                price.scale()
            )));
        }
        if !is_tick_aligned(market, price)
            .map_err(|error| unplaceable(format!("EXEC_LINE_OFF_TICK: {error}")))?
        {
            return Err(unplaceable(format!(
                "EXEC_LINE_OFF_TICK: the {what} {} is off the {} tick grid",
                decimal(price),
                market.code()
            )));
        }
        Ok(())
    };
    let shares = |line: &HumanLine| line.qty.scale() == 0 && line.qty.raw() > 0;
    let mut above = limit;
    for leg in ask.legs {
        on_grid(leg.price, "leg")?;
        if !shares(leg) {
            return Err(unplaceable("QUANTITY: a leg buys whole shares above zero"));
        }
        if leg.price.raw() >= above.raw() {
            return Err(unplaceable(format!(
                "EXEC_LEGS_NOT_DESCENDING: the leg {} is not below the leg before it {}",
                decimal(leg.price),
                decimal(above)
            )));
        }
        limit_in_band(leg.price, terms.price_band)?;
        above = leg.price;
    }
    let lowest_leg = above;
    let stops = ask.stop_lines;
    if let Some(lowest) = stops.last()
        && lowest.price != ask.stop_line
    {
        return Err(unplaceable(format!(
            "TICKET: the lowest stop line {} is not the entry's stop line {}",
            decimal(lowest.price),
            decimal(ask.stop_line)
        )));
    }
    if stops
        .iter()
        .any(|line| line.price.scale() != scale || !shares(line))
    {
        return Err(unplaceable(
            "PRICE_SCALE: a stop line is at the order's price scale, in whole shares",
        ));
    }
    if ask.playbook.is_some() && stops.len() > 1 {
        return Err(unplaceable(
            "EXEC_PLAYBOOK_ONE_STOP_LINE: a playbook lot keeps one stop line — its zone machine \
             raises it",
        ));
    }
    let highest = stops.first().map_or(ask.stop_line, |line| line.price);
    if lowest_leg.raw() <= highest.raw() {
        return Err(HumanRefusal::new(
            BELOW_INVALIDATION,
            format!(
                "the leg {} is not above the highest stop line {} - the line that invalidates it",
                decimal(lowest_leg),
                decimal(highest)
            ),
        ));
    }
    for line in ask.tp_lines {
        on_grid(line.price, "take-profit line")?;
        if !shares(line) || line.price.raw() <= limit.raw() {
            return Err(unplaceable(format!(
                "TP_NOT_ABOVE_ENTRY: the take-profit line {} is above the order's limit {}, in \
                 whole shares",
                decimal(line.price),
                decimal(limit)
            )));
        }
    }
    if let Some(line) = ask.invalidation
        && (line.scale() != scale || line.raw() >= limit.raw() || line.raw() <= ask.stop_line.raw())
    {
        return Err(unplaceable(format!(
            "EXEC_INVALIDATION_OUT_OF_RANGE: the invalidation line {} is below the first leg {} \
             and above the lowest stop line {}",
            decimal(line),
            decimal(limit),
            decimal(ask.stop_line)
        )));
    }
    let overflow = || unplaceable("RISK_OVERFLOW: the ticket's 1R does not fit");
    let starter = if ask.legs.is_empty() {
        None
    } else {
        let risk = |price: Price, qty: Qty| {
            i128::from(price.raw() - ask.stop_line.raw()) * i128::from(qty.raw())
        };
        let budget = ask.legs.iter().fold(risk(limit, ask.quantity), |sum, leg| {
            sum + risk(leg.price, leg.qty)
        });
        let budget = i64::try_from(budget).map_err(|_| overflow())?;
        Some(StarterPlan {
            budget_1r: Money::new(budget, scale).map_err(|_| overflow())?,
            rungs: ask
                .legs
                .iter()
                .enumerate()
                .map(|(index, leg)| PlannedRung {
                    id: format!("leg{}", index + 2),
                    kind: RungKind::Ladder,
                    price: leg.price,
                    qty: leg.qty,
                })
                .collect(),
            origin: LadderOrigin::Person,
        })
    };
    let line = |line: &HumanLine| TicketLine {
        price: line.price,
        qty: line.qty,
    };
    let ticket = (!ask.legs.is_empty()
        || !stops.is_empty()
        || !ask.tp_lines.is_empty()
        || ask.invalidation.is_some())
    .then(|| TicketLines {
        stops: stops.iter().map(line).collect(),
        tps: ask.tp_lines.iter().map(line).collect(),
        invalidation: ask.invalidation,
        legs: (0..ask.legs.len())
            .map(|index| (format!("leg{}", index + 2), ask.confirm_high_value))
            .collect(),
        ended: std::collections::BTreeMap::new(),
    });
    Ok((starter, ticket))
}

/// `price` as a decimal (`66000`, `150.0300`): a cause a person reads.
fn decimal(price: Price) -> String {
    let digits = price.raw().unsigned_abs().to_string();
    let sign = if price.raw() < 0 { "-" } else { "" };
    let scale = usize::from(price.scale());
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    format!("{sign}{whole}.{fraction}")
}

fn number(label: &str, raw: i128, scale: u8) -> Result<NumericObservation, HumanRefusal> {
    NumericObservation::new(label, raw, scale)
        .map_err(|error| unplaceable(format!("TAPE_REFUSED: {error}")))
}
