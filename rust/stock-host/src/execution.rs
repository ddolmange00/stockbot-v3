//! Durable execution composition. Only HostService's fenced writer calls the
//! storage functions. Adapters supply observations, never connections or SQL.
pub mod driver;
mod execd;
pub mod market_feed;
mod runtime;
mod shadow_adapter;
mod storage;
mod tick;
mod view;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use stock_domain::{
    error::DomainError,
    exec_mode::ExecutionMode,
    numeric::{Money, Price},
};
use stock_execution::{
    OrderEvent, OrderIntent, OrderRecord, StrategyIntent, TimeInForce, net_intents,
};
use stock_position::Purpose;
use stock_runtime::tape::{DecisionStep, StepKind};

pub(crate) use execd::*;
pub(crate) use runtime::*;
pub(crate) use shadow_adapter::fee_at_scale;
pub use shadow_adapter::{
    AccountObservation, ArmResults, BookReconcile, KIS_ORD_DVSN_LIMIT, KIS_ORD_DVSN_MARKET,
    KIS_ORDER_CASH_PATH, KIS_US_ORDER_PATH, KrOrderRouting, MarketSnapshot, OrderRouting,
    ShadowExecutionAdapter, ShadowVenue, US_MARKET_SELL_AGGRESSION_BP, UsExchange, UsOrderRouting,
};
pub(crate) use storage::*;
pub use tick::{
    AllocationCommit, CancelRequest, CandidateCommit, OpenRun, PositionCommit, RunLink, RunOpening,
    RunnerState, StoredCandidate, StoredPosition, TickCommit, TickReceipt,
};
pub use view::{
    CapitalView, ExecutionEventRecord, KillView, LotAttribution, OpenLot, ProtectHandoff,
    WorkingOrder,
};

pub(crate) type Result<T> = std::result::Result<T, DomainError>;

pub(crate) fn invalid(error: impl std::fmt::Display) -> DomainError {
    DomainError::InvalidField {
        field: "durable execution".into(),
        reason: error.to_string(),
    }
}
pub(crate) fn json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(invalid)
}
pub(crate) fn decode<T: serde::de::DeserializeOwned>(value: &str) -> Result<T> {
    serde_json::from_str(value).map_err(invalid)
}
pub(crate) fn digest(value: &impl Serialize) -> Result<String> {
    use sha2::{Digest, Sha256};
    Ok(hex::encode(Sha256::digest(json(value)?.as_bytes())))
}

/// Runtime-produced strategy decisions. Mode is deliberately not a strategy
/// input: HostService supplies its immutable non-live execution profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionPlan {
    pub intents: Vec<StrategyIntent>,
    pub intent_revision: u32,
    pub expected_account_revision: u64,
    pub expected_position_revision: u64,
    pub purpose: Purpose,
    pub tif: TimeInForce,
    pub reservation_price: Price,
    pub fee_budget: Money,
    /// The real upstream decision prefix (facts, candidate, scenario, intent).
    pub decision: DecisionStep,
}

impl ExecutionPlan {
    pub(crate) fn order(&self) -> Result<OrderIntent> {
        let first = self
            .intents
            .first()
            .ok_or_else(|| invalid("empty intent batch"))?;
        if self.intents.len() > 64
            || self.reservation_price.raw() <= 0
            || self.fee_budget.raw() < 0
            || self.fee_budget.scale() != self.reservation_price.scale()
            || self.decision.item(StepKind::EntryPmIntent).is_none()
            || self.decision.item(StepKind::CapitalDecision).is_some()
            || self.decision.item(StepKind::OrderIntent).is_some()
        {
            return Err(invalid("invalid intent batch or decision prefix"));
        }
        for intent in &self.intents {
            if intent.lot_id().is_none() || intent.provenance().is_none() {
                return Err(invalid("lot and economic provenance are required"));
            }
        }
        let net =
            net_intents(first.account(), first.instrument_id(), &self.intents).map_err(invalid)?;
        let delta = net
            .broker_delta()
            .ok_or_else(|| invalid("no external delta"))?;
        let order = OrderIntent::from_broker_order(
            delta,
            &net,
            net.submit_identity()
                .ok_or_else(|| invalid("missing submit identity"))?,
            self.intent_revision,
            self.expected_position_revision,
            self.tif,
        )
        .map_err(invalid)?;
        if order.side() == stock_position::Side::Buy && !self.purpose.is_new_risk()
            || order.side() == stock_position::Side::Sell && self.purpose.is_new_risk()
            || order.limit_price().is_some_and(|p| {
                p.scale() != self.reservation_price.scale()
                    || order.side() == stock_position::Side::Buy
                        && p.raw() > self.reservation_price.raw()
            })
        {
            return Err(invalid("purpose or reservation bound disagrees with order"));
        }
        Ok(order)
    }
}

/// Immutable, validated runtime-to-execd handoff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntentHandoff {
    pub plan: ExecutionPlan,
    pub order: OrderIntent,
    pub mode: ExecutionMode,
}
impl IntentHandoff {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.plan.order()? != self.order
            || !matches!(
                self.mode,
                ExecutionMode::Replay | ExecutionMode::Shadow | ExecutionMode::LiveDryRun
            )
        {
            return Err(invalid("handoff mismatch or broker write mode disabled"));
        }
        Ok(())
    }
    pub(crate) fn account(&self) -> &stock_execution::AccountKey {
        self.plan.intents[0].account()
    }
}

/// Execd-produced, causally ordered event. Runtime replays the same reducer;
/// event identity and expected revision fence duplicate/out-of-order delivery.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionUpdate {
    pub event_id: String,
    pub intent_id: String,
    pub expected_revision: u64,
    pub event: OrderEvent,
    pub occurred_at_ns: i64,
    /// The permit an order went on (`IMP-40` §10), on the two events that act
    /// on one — `PreflightPassed` and `Submitted` — and on no other. Absent
    /// from the document when absent, so every earlier event reads unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preflight: Option<PreflightRecord>,
}

/// What preflight let an order past: the permit's warnings in the order they
/// were found, and whether an operator must be told.
///
/// A protective `MARKET` `SELL` passes check 13 without a usable quote
/// (`QUOTE_ABSENT`, `QUOTE_PAST_TOLERANCE`, `QUOTE_UNHEALTHY`, then
/// `PROTECTIVE_OVERRIDE`), and a stale market or an engaged kill leave their own
/// warnings; `OrderEvent::PreflightPassed` carries no field, so this is where
/// that evidence stays durable — in the event's own `event_json`, beside the
/// order it let through.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreflightRecord {
    /// `stock_execution::Warn::code` of each warning, in the order preflight
    /// found them. Contract strings, because `Warn` is serialize-only.
    pub warnings: Vec<String>,
    /// `PreflightPermit::needs_operator`.
    pub needs_operator: bool,
}

impl From<&stock_execution::PreflightPermit> for PreflightRecord {
    fn from(permit: &stock_execution::PreflightPermit) -> PreflightRecord {
        PreflightRecord {
            warnings: permit
                .warnings
                .iter()
                .map(|warning| warning.code().to_owned())
                .collect(),
            needs_operator: permit.needs_operator(),
        }
    }
}

/// Adapter-supplied account/instrument truth. No missing observation is ever
/// converted to an empty account. Full fill identities are needed for recovery.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconcileObservation {
    pub observation_id: String,
    pub account_id: String,
    pub instrument_id: stock_domain::instrument::InstrumentId,
    pub observed_at_ns: i64,
    pub valid_until_ns: i64,
    pub position_qty: Option<stock_domain::numeric::Qty>,
    pub orders: Vec<ObservedOrder>,
    /// What the broker enumerated; absence is judged per scope, never by guess.
    pub scope: ObservationScope,
}

/// Execd → runtime: broker answers that each repeat, field for field, the
/// answer the runtime already holds for its pair — the same account,
/// instrument, scope, position and orders — under a new name and new instants
/// (`Wire::ExecutionTruthRenewal`).
///
/// 2026-09-27..10-01 every one of execd's 2,764,671 truth frames was such a
/// repeat (flat candidate pairs restated every 5 s, one frame, one outbox row
/// and two receipts each). A renewal carries many of them in one frame. The
/// runtime rebuilds each entry's full observation from the answer it holds and
/// judges it exactly as it would the full frame (`runtime_renewal`), so its
/// truth is the one the full frames would have left; an entry whose answer the
/// runtime does not hold is refused, never guessed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TruthRenewal {
    pub entries: Vec<RenewedTruth>,
}

/// One renewed answer: the new name and instants of an observation whose
/// answer is the one [`answer_digest`] names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenewedTruth {
    pub account_id: String,
    pub instrument_id: stock_domain::instrument::InstrumentId,
    pub observation_id: String,
    pub observed_at_ns: i64,
    pub valid_until_ns: i64,
    /// [`answer_digest`] of the answer repeated.
    pub answer: String,
}

/// SHA-256 (hex) of an observation without its name and instants: the
/// answer itself — account, instrument, position, orders and scope.
///
/// # Errors
///
/// A serialization failure.
pub fn answer_digest(observation: &ReconcileObservation) -> serde_json::Result<String> {
    use sha2::Digest as _;
    let answer = ReconcileObservation {
        observation_id: String::new(),
        observed_at_ns: 0,
        valid_until_ns: 0,
        ..observation.clone()
    };
    Ok(hex::encode(sha2::Sha256::digest(serde_json::to_vec(
        &answer,
    )?)))
}

impl RenewedTruth {
    /// The renewal of `observation`.
    ///
    /// # Errors
    ///
    /// A serialization failure.
    pub fn of(observation: &ReconcileObservation) -> serde_json::Result<RenewedTruth> {
        Ok(RenewedTruth {
            account_id: observation.account_id.clone(),
            instrument_id: observation.instrument_id.clone(),
            observation_id: observation.observation_id.clone(),
            observed_at_ns: observation.observed_at_ns,
            valid_until_ns: observation.valid_until_ns,
            answer: answer_digest(observation)?,
        })
    }

    /// The full observation this entry renews `held` into, when `held` is the
    /// answer it names; `None` when it is not.
    ///
    /// # Errors
    ///
    /// A serialization failure.
    pub fn renew(
        &self,
        held: &ReconcileObservation,
    ) -> serde_json::Result<Option<ReconcileObservation>> {
        if held.account_id != self.account_id
            || held.instrument_id != self.instrument_id
            || answer_digest(held)? != self.answer
        {
            return Ok(None);
        }
        Ok(Some(ReconcileObservation {
            observation_id: self.observation_id.clone(),
            observed_at_ns: self.observed_at_ns,
            valid_until_ns: self.valid_until_ns,
            ..held.clone()
        }))
    }
}

/// What a broker answer enumerated. A missing local order means something
/// different under each scope, so the adapter states the scope and the chain
/// judges absence against it instead of treating every listing the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ObservationScope {
    /// Every order the broker knows for this account/instrument, sealed ones
    /// included: any local order absent here diverges.
    AllOrders,
    /// Only working orders — the routine KIS open-order listing. A sealed local
    /// order (terminal, every fill attributed) is expected to be absent and is
    /// recorded MATCHED by absence; a working local order absent here diverges.
    OpenOrders,
    /// Truncated, paginated short or partially failed: nothing is judged matched.
    Partial,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedOrder {
    pub intent_id: String,
    pub broker_order_id: stock_position::OrderId,
    pub state: stock_domain::execution::OrderState,
    pub cumulative_filled: stock_domain::numeric::Qty,
    pub cancelled: stock_domain::numeric::Qty,
    pub avg_fill_price: Option<Price>,
    pub fills: Vec<ObservedFill>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedFill {
    pub fill_id: stock_position::FillId,
    pub qty: stock_domain::numeric::Qty,
    pub price: Price,
    pub fee: Money,
}

/// Non-network seam: physical submit is not a method on this interface.
/// Shadow/replay/backtest adapters can evaluate a fill model; live-dry only
/// builds the payload and never calls simulate. Broker observations enter via
/// the same intake/reconcile methods, with explicit evidence origins.
pub trait ExecutionAdapter {
    fn preflight(
        &mut self,
        handoff: &IntentHandoff,
        now_ns: i64,
    ) -> std::result::Result<PreflightInput, String>;
    fn build_payload(
        &mut self,
        order: &OrderIntent,
    ) -> std::result::Result<serde_json::Value, String>;
    fn simulate(&mut self, order: &OrderRecord) -> std::result::Result<Vec<OrderEvent>, String>;

    /// The venue's answer to a cancel of `order`, which execd has already moved
    /// to `PENDING_CANCEL` (`IMP-40` §13, §17).
    ///
    /// The answer is broker truth about the order, in the order it happened:
    /// fills the venue executed before the cancel reached it (execd has not seen
    /// them yet), then `CancelAck` for exactly the remainder that was still
    /// working, or `CancelRejected` when the venue refuses and keeps the order
    /// working. An order the venue had already filled completely is answered
    /// with its fills and no acknowledgement — the cancel is refused by the
    /// broker stating the fill. `Err` is an answer that never arrived: execd
    /// records it as `UNKNOWN_RECOVERY` and only reconciliation resolves it, so
    /// no capital is released on it.
    ///
    /// Like `simulate`, this has no physical side effect in any mode this build
    /// supports; a live adapter is where a real cancel request would be sent.
    fn cancel(&mut self, order: &OrderRecord) -> std::result::Result<Vec<OrderEvent>, String>;

    /// What the venue did with a working order since execd last heard of it
    /// (`IMP-40` §13, `IMP-80` §2, §5, §7), as of `now_ns`.
    ///
    /// `order` is execd's durable record of an order the venue holds — `ACK` or
    /// `PARTIAL`, with no cancel in flight. The answer is broker truth relative
    /// to that record, in the order it happened: every fill the record does not
    /// hold yet, then — when the order's deadline passed on the venue —
    /// `CancelRequested` and `CancelAck` for exactly what is still working after
    /// those fills. Nothing new: an empty answer. It may rest on nothing the
    /// venue learned after `now_ns`. `Err` is a poll that went unanswered, which
    /// says nothing about the order: it stays as it is and is asked again.
    ///
    /// A venue that pushes its news instead — a live broker's execution
    /// notices, through `HostService::intake_execution` — answers nothing here,
    /// which is the default. Like `simulate`, no physical side effect.
    fn progress(
        &mut self,
        _order: &OrderRecord,
        _now_ns: i64,
    ) -> std::result::Result<Vec<OrderEvent>, String> {
        Ok(Vec::new())
    }

    /// The `IMP-80` §9 three-arm results the last `simulate` produced for
    /// `intent_id`, when this adapter prices arms at all.
    ///
    /// Separate from `simulate`'s return rather than folded into it: the chain
    /// consumes `Vec<OrderEvent>` — the headline arm — to drive the order FSM,
    /// and reads this to persist the other two. An adapter that answers with
    /// scripted events produces no arm result, so the default is [`None`] and the
    /// chain writes no `execution_shadow_results` row rather than inventing one.
    fn shadow_results(&self, _intent_id: &str) -> Option<&ArmResults> {
        None
    }
}
pub struct PreflightInput {
    pub broker: stock_execution::BrokerSnapshot,
    pub market: stock_execution::MarketState,
    pub quote: Option<stock_execution::PreflightQuote>,
    pub account: stock_execution::CapitalAccountSnapshot,
}

/// Injected deterministic crash points. BeforeCommit rolls back the whole
/// reservation/handoff, fill/ACK or tick transaction; other boundaries keep
/// exactly the already-committed prefix. No test-only shortcut performs domain
/// effects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CrashPoint {
    #[default]
    None,
    BeforeCommit,
    AfterReservation,
    AfterIntent,
    BeforeAdapter,
    AfterAdapter,
    AfterEvent,
    /// `commit_tick`'s transaction committed and the process dies before the
    /// caller hears of it: every row of the tick is durable, the call is `Err`.
    AfterCommit,
}
pub(crate) fn crash(at: CrashPoint, expected: CrashPoint) -> Result<()> {
    if at == expected {
        Err(invalid(format!("injected crash: {at:?}")))
    } else {
        Ok(())
    }
}

pub(crate) fn load(conn: &Connection, id: &str) -> Result<(IntentHandoff, OrderRecord)> {
    let (request, record): (String, String) = conn.query_row(
        "SELECT request_json, record_json FROM execution_intents WHERE intent_id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let handoff: IntentHandoff = decode(&request)?;
    handoff.validate()?;
    let record: OrderRecord = decode(&record)?;
    if record.intent() != &handoff.order {
        return Err(invalid("record/handoff mismatch"));
    }
    Ok((handoff, record))
}
pub(crate) fn fresh(conn: &Connection, account: &str, instrument: &str, now: i64) -> Result<bool> {
    Ok(conn.query_row("SELECT state='MATCHED' AND observed_at_ns <= ?3 AND valid_until_ns >= ?3 FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
        rusqlite::params![account,instrument,now], |r| r.get(0)).optional()?.unwrap_or(false))
}
