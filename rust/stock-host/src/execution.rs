//! Durable execution composition. Only HostService's fenced writer calls the
//! storage functions. Adapters supply observations, never connections or SQL.
pub mod driver;
mod execd;
pub mod extended_hours;
mod kill_source;
pub mod kis_venue;
// The per-account live approval (ON) a live venue's preflight reads
// (STAGE-BOUNDARIES 9-2): `human.sqlite` `live_account_approvals`, read only.
pub mod live_approval;
pub mod live_caps;
pub mod market_feed;
// The one-name paper test (`src/bin/kis-paper-one-name.rs`): only the build
// with the order sender has it.
#[cfg(feature = "kis-paper-order")]
pub mod paper_one_name;
mod runtime;
mod shadow_adapter;
pub mod share_actions;
mod storage;
mod tick;
// The Toss live venue (STAGE-BOUNDARIES 9-4): logic always built; its client
// I/O (`toss_venue::api`) only with the `toss-live` feature.
pub mod toss_venue;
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
pub use kill_source::{
    KILL_SOURCE_UNREADABLE, KillRead, KillSource, NoKillSource, RuntimeKillReader,
};
pub(crate) use runtime::*;
pub use runtime::{
    LotActionOutcome, OrderFillTotals, Restated, Restatement, unnamed_order_totals,
    unnamed_step_instants,
};
pub(crate) use shadow_adapter::fee_at_scale;
pub use shadow_adapter::{
    AccountObservation, ArmResults, BookReconcile, KIS_ORD_DVSN_LIMIT, KIS_ORD_DVSN_MARKET,
    KIS_ORDER_CASH_PATH, KIS_US_ORDER_PATH, KrOrderRouting, MarketSnapshot,
    NXT_MARKET_SELL_AGGRESSION_BP, OrderRouting, ShadowExecutionAdapter, ShadowVenue,
    US_MARKET_SELL_AGGRESSION_BP, UsExchange, UsOrderRouting, nxt_marketable_sell_limit,
};
pub(crate) use storage::*;
pub use storage::{BrokerAttempt, mask_digit_runs};
pub use tick::{
    AllocationCommit, CancelRequest, CandidateCommit, CandidateDrop, DayRecords, HoldRecord,
    HumanResolution, HumanResolutionKind, HumanWait, JudgeEntityKind, JudgeLastDecision,
    JudgeViewRow, JudgeViewSubject, PositionCommit, RunnerState, StoredCandidate, StoredPosition,
    TickCommit, TickReceipt,
};
pub use view::{
    BrokerTruthStamp, CapitalView, ExecutionEventRecord, KillView, LotAttribution, OpenLot,
    ProtectHandoff, WorkingOrder,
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
    /// The session's daily price limits the order was planned under (KRX
    /// 하한가·상한가, review D-5-BAND): preflight check 10 refuses a `LIMIT`
    /// outside them. `None` when not known or not fixed — nothing is refused
    /// for it, and the planner states why on its decision. A plan on file
    /// from before has none (`default`), and a plan without one serializes as
    /// it did (`skip_serializing_if`): its digest and would-submit payload do
    /// not move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_band: Option<stock_execution::PriceBand>,
    /// The session the order is for (정민님 결정 ⑦, `OrderSession`): an
    /// extended session's protective `SELL` only. Absent when `REGULAR`, so
    /// every plan on file keeps its digest and would-submit payload.
    #[serde(
        default,
        skip_serializing_if = "stock_execution::OrderSession::is_regular"
    )]
    pub session: stock_execution::OrderSession,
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
        .and_then(|order| order.with_session(self.session))
        // A human command's high-value confirmation (§9-3): the order's when every intent of
        // the plan states it.
        .map(|order| {
            order.with_high_value_confirmed(
                self.intents
                    .iter()
                    .all(StrategyIntent::high_value_confirmed),
            )
        })
        .map_err(invalid)?;
        // An extended session takes a protective exit only (정민님 결정 ⑦).
        if !self.session.is_regular() && self.purpose != Purpose::ProtectiveExit {
            return Err(invalid("an extended session takes a protective exit only"));
        }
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
    /// A broker order that already happened, entered by an operator
    /// (`crate::paper_adopt`): execd never sends it — it records the broker's
    /// declared answer and fills ([`AdoptedOrder`]). Absent from every other
    /// handoff's document, so each one on file reads and hashes as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted: Option<AdoptedOrder>,
    /// The cost schedule the account's venue books its fills with, as the runtime declares it
    /// (`HostService::declare_account_fees`, owner 2026-10-28): what an unnamed step of the
    /// order — shares only the broker's daily-order row counted, so no fill notice and no fee
    /// of the venue's — is charged ([`HandoffFees`], `storage::step_fee`). Absent from a handoff
    /// of an account the runtime declared none for, and from every one written before, so
    /// those read and hash as before (their steps keep the plan's fee budget).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fees: Option<HandoffFees>,
}

/// An account's cost schedule ([`stock_execution::FeeSchedule`]) as an [`IntentHandoff`]
/// carries it: the schedule's own version, effective date and rates, read from it
/// ([`HandoffFees::of`]) and rebuilt through its constructor ([`HandoffFees::schedule`]) — no
/// rate is restated here. KR-PAPER-1 2026-10-22·23 / US-PAPER-1 2026-10-21..23: the unnamed steps
/// booked the plan's fee budget (a buy's `ceil(qty × limit × commission) + (qty − 1)` share, a
/// sell's 0 — no sell tax) where the venue charges the schedule's fee.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "market")]
pub enum HandoffFees {
    /// KR cash equity ([`stock_data::cost::KrCostModel`]).
    #[serde(rename = "KR")]
    Kr {
        /// The schedule's version (`KR-KIS-PAPER-CONTEST-2026`, …).
        version: String,
        /// Its effective date (ISO).
        effective_from: String,
        /// Commission, both sides, as a fraction of notional.
        commission_rate: Price,
        /// 증권거래세 on the sell, as a fraction of notional.
        tax_rate: Price,
        /// Per-side MARKET slippage (never charged on a fill).
        slippage_rate: Price,
    },
    /// US cash equity ([`stock_data::cost::UsCostModel`]).
    #[serde(rename = "US")]
    Us {
        /// The schedule's version (`US-KIS-PAPER-2026`, …).
        version: String,
        /// Its effective date (ISO).
        effective_from: String,
        /// Commission, both sides, as a fraction of notional.
        commission_rate: Price,
        /// SEC fee on the sell, as a fraction of notional.
        sec_fee_rate: Price,
        /// FINRA TAF on the sell, per share.
        taf_per_share: Money,
        /// The TAF's cap per trade.
        taf_cap_per_trade: Money,
        /// Per-side MARKET slippage (never charged on a fill).
        slippage_rate: Price,
    },
}

impl HandoffFees {
    /// `schedule` as a handoff carries it.
    pub fn of(schedule: &stock_execution::FeeSchedule) -> HandoffFees {
        match schedule {
            stock_execution::FeeSchedule::Kr(model) => HandoffFees::Kr {
                version: model.version().as_str().to_owned(),
                effective_from: model.effective_from().to_owned(),
                commission_rate: model.commission_rate(),
                tax_rate: model.tax_rate(),
                slippage_rate: model.slippage_rate(),
            },
            stock_execution::FeeSchedule::Us(model) => HandoffFees::Us {
                version: model.version().as_str().to_owned(),
                effective_from: model.effective_from().to_owned(),
                commission_rate: model.commission_rate(),
                sec_fee_rate: model.sec_fee_rate(),
                taf_per_share: model.taf_per_share(),
                taf_cap_per_trade: model.taf_cap_per_trade(),
                slippage_rate: model.slippage_rate(),
            },
        }
    }

    /// The schedule again, through its own constructor (which refuses what it always refuses).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a version, a date or a rate the model refuses.
    pub fn schedule(&self) -> Result<stock_execution::FeeSchedule> {
        use stock_data::cost::{CostModelVersion, KrCostModel, UsCostModel};
        Ok(match self {
            HandoffFees::Kr {
                version,
                effective_from,
                commission_rate,
                tax_rate,
                slippage_rate,
            } => stock_execution::FeeSchedule::Kr(
                KrCostModel::new(
                    CostModelVersion::new(version.clone()).map_err(invalid)?,
                    effective_from.clone(),
                    *commission_rate,
                    *tax_rate,
                    *slippage_rate,
                )
                .map_err(invalid)?,
            ),
            HandoffFees::Us {
                version,
                effective_from,
                commission_rate,
                sec_fee_rate,
                taf_per_share,
                taf_cap_per_trade,
                slippage_rate,
            } => stock_execution::FeeSchedule::Us(
                UsCostModel::new(
                    CostModelVersion::new(version.clone()).map_err(invalid)?,
                    effective_from.clone(),
                    *commission_rate,
                    *sec_fee_rate,
                    *taf_per_share,
                    *taf_cap_per_trade,
                    *slippage_rate,
                )
                .map_err(invalid)?,
            ),
        })
    }
}

/// What the broker did with an order this platform never sent (`crate::paper_adopt`, owner
/// 2026-10-21): its order number as the venue names it, and every fill with the broker's own
/// instant. Execd turns it into the order's events (`PreflightPassed` with
/// [`ADOPTED_BROKER_ORDER`], `Submitted`, `Ack`, each `Fill`) in place of a send.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptedOrder {
    /// The venue's order id (`kis-paper:<yyyymmdd>:<ODNO>`).
    pub broker_order_id: stock_position::OrderId,
    /// The broker branch that took it (`KRX_FWDG_ORD_ORGNO`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broker_org_no: Option<String>,
    /// When the broker took it (wall ns).
    pub submitted_at_ns: i64,
    /// Every fill, in time order; together the whole order.
    pub fills: Vec<AdoptedFill>,
}

impl AdoptedOrder {
    /// A `PAPER` order only; fills that are the whole order, each above zero at its scale, on
    /// or after the order's instant; a non-negative fee.
    fn validate(&self, order: &OrderIntent, mode: ExecutionMode) -> Result<()> {
        if mode != ExecutionMode::Paper {
            return Err(invalid("only a PAPER order is adopted"));
        }
        let mut total = 0_i64;
        for fill in &self.fills {
            if fill.qty.scale() != order.qty().scale()
                || fill.qty.raw() <= 0
                || fill.price.raw() <= 0
                || fill.fee.raw() < 0
                || fill.at_ns < self.submitted_at_ns
            {
                return Err(invalid("an adopted fill is not a fill of the order"));
            }
            total = total
                .checked_add(fill.qty.raw())
                .ok_or_else(|| invalid("adopted fills overflow"))?;
        }
        if self.fills.is_empty() || total != order.qty().raw() || self.submitted_at_ns <= 0 {
            return Err(invalid("adopted fills are not the whole order"));
        }
        Ok(())
    }
}

/// One fill of an [`AdoptedOrder`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptedFill {
    /// The fill's id.
    pub fill_id: stock_position::FillId,
    /// Shares.
    pub qty: stock_domain::numeric::Qty,
    /// Price.
    pub price: Price,
    /// Fee charged on it (the account's cost schedule).
    pub fee: Money,
    /// When it filled (wall ns).
    pub at_ns: i64,
}

/// The warning an adopted order's `PreflightPassed` carries: nothing was checked or sent here,
/// the order is the broker's record.
pub const ADOPTED_BROKER_ORDER: &str = "ADOPTED_BROKER_ORDER";
impl IntentHandoff {
    /// The plan and the order agree, and the mode is one this build drives:
    /// the three counterfactual modes, `PAPER` — sent to a broker's simulated
    /// venue only through [`BrokerAdapter`] and its own authority
    /// (`DurableExecution::drive_broker`) — and the two live modes, sent to a
    /// live venue only through [`BrokerAdapter`] under the account's live
    /// approval (`DurableExecution::drive_live`, preflight check 5,
    /// `STAGE-BOUNDARIES.md` §9-2). Every other drive refuses both; the
    /// runtime hands a plan off live only for an account it declares live
    /// (`commit_tick`), never a whole tick.
    pub(crate) fn validate(&self) -> Result<()> {
        if self.plan.order()? != self.order
            || !matches!(
                self.mode,
                ExecutionMode::Replay
                    | ExecutionMode::Shadow
                    | ExecutionMode::LiveDryRun
                    | ExecutionMode::Paper
                    | ExecutionMode::LimitedLive
                    | ExecutionMode::ProductionLive
            )
        {
            return Err(invalid("handoff mismatch or broker write mode disabled"));
        }
        if let Some(adopted) = &self.adopted {
            adopted.validate(&self.order, self.mode)?;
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
///
/// Execd sends none since FIX-1025 A11 (2026-10-25); the runtime still takes
/// one an older release left in the outbox, until B7 retires the frame.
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

/// Non-network seam: physical submit is not a method on this interface (the
/// broker send is [`BrokerAdapter`], a separate trait the Shadow and live-dry
/// drives never take).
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
}
pub struct PreflightInput {
    pub broker: stock_execution::BrokerSnapshot,
    pub market: stock_execution::MarketState,
    pub quote: Option<stock_execution::PreflightQuote>,
    pub account: stock_execution::CapitalAccountSnapshot,
}

// ───────────────────────────────────────────── the broker boundary (PAPER)

/// How a broker refused an order before taking it — the `IN-0058` categories
/// a refusal can carry. None of them is retried by execd: the order is
/// `REJECTED` with the category and the broker's own code, and a new decision
/// is the runner's, as a new intent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BrokerRefusal {
    /// A business refusal (`rt_cd != "0"`): price, quantity, cash, session.
    PermanentReject,
    /// The broker's per-second limit (`EGW00201`/HTTP 429): refused before
    /// acceptance.
    RateLimit,
    /// The access token was refused. New broker actions stop until the venue
    /// has a usable token again.
    Auth,
    /// The paper account can no longer take orders (`40910000`).
    AccountExpired,
    /// The broker refused a `SELL` while a `BUY` of the account worked on the
    /// symbol (Toss `409 opposite-pending-order-exists`, safety audit CRIT-4):
    /// nothing was placed; the venue is cancelling the `BUY`, an operator is
    /// told, and the exit goes again as a new intent — the same key would be
    /// answered with the same refusal for ten minutes.
    OppositeOrderPending,
}

impl BrokerRefusal {
    /// The contract spelling.
    pub const fn code(self) -> &'static str {
        match self {
            BrokerRefusal::PermanentReject => "PERMANENT_REJECT",
            BrokerRefusal::RateLimit => "RATE_LIMIT",
            BrokerRefusal::Auth => "AUTH",
            BrokerRefusal::AccountExpired => "ACCOUNT_EXPIRED",
            BrokerRefusal::OppositeOrderPending => "OPPOSITE_ORDER_PENDING",
        }
    }

    /// The `IN-0058` class (`stock_execution::BrokerErrorClass`). An expired
    /// paper account is an `AUTH` failure: no order exists and none will
    /// until a human renews the account.
    pub const fn class(self) -> stock_execution::BrokerErrorClass {
        match self {
            BrokerRefusal::PermanentReject => stock_execution::BrokerErrorClass::PermanentReject,
            BrokerRefusal::RateLimit => stock_execution::BrokerErrorClass::RateLimit,
            BrokerRefusal::Auth | BrokerRefusal::AccountExpired => {
                stock_execution::BrokerErrorClass::Auth
            }
            // The venue is not taking this order now — a state that ends
            // when the BUY does, not a refusal of the order itself.
            BrokerRefusal::OppositeOrderPending => stock_execution::BrokerErrorClass::MarketState,
        }
    }
}

/// What one order send became. Exactly one send per intent: nothing here is a
/// reason to send again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrokerSubmitOutcome {
    /// The broker took the order and named it.
    Accepted {
        /// The broker's order identity, as execd records it.
        broker_order_id: stock_position::OrderId,
        /// The broker's message code.
        msg_cd: String,
        /// The branch the broker forwarded the order to, when the answer
        /// stated it (KIS `KRX_FWDG_ORD_ORGNO`): what a cancel names, kept on
        /// the attempt so a restarted execd can still cancel.
        broker_org_no: Option<String>,
    },
    /// The broker refused the order before taking it.
    Refused {
        /// Which kind of refusal.
        refusal: BrokerRefusal,
        /// The broker's own code (`msg_cd`, or the HTTP status when it sent
        /// none).
        code: String,
        /// The broker's message, bounded, without account identity.
        msg: String,
    },
    /// Nothing left this process: a refusal of the request before it was sent
    /// (no token, a host check, a malformed body, a request withdrawn before
    /// the I/O thread started it). The order is `REJECTED`; nothing is unknown.
    NotSent {
        /// Why.
        reason: String,
    },
    /// The request was withdrawn before the broker I/O started it — proven:
    /// the I/O's queue gave it up and will never send it
    /// (`stock_broker_kis::net::service::SendAnswer::Withdrawn`). Nothing
    /// left, and nothing is decided: the attempt stays `PENDING` and the same
    /// intent may be sent again by this process while the adapter still holds
    /// the proof ([`BrokerAdapter::unsent_since`]). A restart loses the proof,
    /// and the `PENDING` attempt becomes `UNKNOWN` as any other.
    Withdrawn {
        /// Why.
        reason: String,
    },
    /// The request may have reached the broker and its fate is unknown: the
    /// order is `UNKNOWN_RECOVERY` until reconciliation names it.
    Ambiguous {
        /// Where certainty was lost.
        stage: String,
        /// The broker's code, when a reply carried one.
        code: Option<String>,
    },
}

/// What a venue answered to a cancel of a working order execd holds in
/// `PENDING_CANCEL`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrokerCancelOutcome {
    /// Broker truth since the venue last answered, in the order it happened:
    /// fills, then `CancelAck` once the broker confirmed the cancel, or
    /// `CancelRejected` when it refused it. Empty: nothing confirmed yet — the
    /// cancel is in flight and is not sent again.
    Answered(Vec<OrderEvent>),
    /// Nothing was sent this time (no usable token, the venue down, the
    /// branch number unknown): the order stays `PENDING_CANCEL` and the venue
    /// is asked again later. Never `UNKNOWN`: nothing is unknown.
    NotSent {
        /// Why.
        reason: String,
    },
    /// The cancel request may have reached the broker and its answer was
    /// lost: `UNKNOWN_RECOVERY` until reconciliation.
    Ambiguous {
        /// Where certainty was lost.
        reason: String,
    },
}

/// A venue's refusal of an order whose time in force it cannot state: the KIS
/// paper venue and the Shadow venue's would-submit (the KIS body) take `DAY`
/// alone; Toss takes `DAY`, `OPG` (KR) and `CLS` (US `LIMIT`). Escalated when
/// the order was a protective exit — it can never go as asked.
pub const VENUE_TIF_UNSUPPORTED: &str = "VENUE_TIF_UNSUPPORTED";

/// O-30: a drive whose preflight could not state the order's market (the adapter's own
/// words follow it in the driver's refusal: `PREFLIGHT_UNOBSERVED: <why>`). The intent stays
/// as it was and is driven again on the next tick — a refusal of the observation, not of the
/// order; it holds no other order's send (`driver.rs`, "One send a tick").
pub const PREFLIGHT_UNOBSERVED: &str = "PREFLIGHT_UNOBSERVED";

/// A venue's own refusal of an order before preflight — a capability of the
/// venue the order does not meet (the paper contest's tradable list). Recorded
/// as `PreflightDenied` with this value as its reason, in the same shape as a
/// `stock_execution::PreflightDeny` (`reason`, `detail`, `escalate`), and a
/// `check` naming where it came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VenueDeny {
    /// Always `VENUE_CAPABILITY`.
    pub check: &'static str,
    /// The refusal's contract code.
    pub reason: &'static str,
    /// What exactly, with the offending values. Never an account number.
    pub detail: String,
    /// Whether an operator must be told.
    pub escalate: bool,
}

impl VenueDeny {
    /// A capability refusal.
    pub fn new(reason: &'static str, detail: impl Into<String>, escalate: bool) -> VenueDeny {
        VenueDeny {
            check: "VENUE_CAPABILITY",
            reason,
            detail: detail.into(),
            escalate,
        }
    }
}

/// The physical boundary to a broker — separate from [`ExecutionAdapter`],
/// which stays a non-network seam, so the Shadow and live-dry paths cannot
/// reach a send by type.
///
/// Only `DurableExecution::drive_broker` / `drive_live` call it: for a `PAPER`
/// intent whose preflight (`stock_execution::preflight_with_paper`) routed it
/// to [`stock_execution::Route::Broker`] on a
/// [`stock_execution::PaperVenueAuthority`] the deployment's environment loader
/// made, or for a live intent routed there on its account's
/// [`stock_execution::ApprovalEvidence`]. A venue takes only the modes of its
/// kind ([`stock_execution::BrokerVenue::takes`]). The adapter is the one place
/// the broker account number lives; nothing it returns carries it.
pub trait BrokerAdapter {
    /// The venue this adapter sends to — the value
    /// `execution_broker_submits.venue` records.
    fn venue(&self) -> stock_execution::BrokerVenue;

    /// Whether the venue takes this order at all (a capability of the venue,
    /// judged before preflight). `purpose` lets a venue refuse new risk and
    /// still pass a protective exit.
    ///
    /// # Errors
    ///
    /// The venue's refusal.
    fn admit(&self, order: &OrderIntent, purpose: Purpose) -> std::result::Result<(), VenueDeny>;

    /// [`BrokerAdapter::admit`] with the plan's reservation price — the bound
    /// a `MARKET` order's cash was reserved at, for a venue that holds new
    /// risk to a notional cap (the live venue's `[[live]]` caps). The default
    /// is [`BrokerAdapter::admit`]: a venue without caps decides as it always
    /// did.
    ///
    /// # Errors
    ///
    /// The venue's refusal.
    fn admit_planned(
        &self,
        order: &OrderIntent,
        purpose: Purpose,
        reservation_price: Option<Price>,
    ) -> std::result::Result<(), VenueDeny> {
        let _ = reservation_price;
        self.admit(order, purpose)
    }

    /// The request the venue would send for `order`, with every broker
    /// account field masked — the `execution_would_submits` payload. A
    /// function of the intent alone, so a re-drive states it again unchanged.
    ///
    /// # Errors
    ///
    /// An order the venue cannot express.
    fn payload(&mut self, order: &OrderIntent) -> std::result::Result<serde_json::Value, String>;

    /// Sends `order` once — never again, whatever the answer, except after a
    /// proven non-send ([`BrokerSubmitOutcome::Withdrawn`]).
    fn submit(&mut self, order: &OrderIntent, now_ns: i64) -> BrokerSubmitOutcome;

    /// When this adapter withdrew `intent_id`'s last send before it left
    /// ([`BrokerSubmitOutcome::Withdrawn`]), and still holds that proof: the
    /// one case a `PENDING` attempt may be sent again. `None` — the default,
    /// and always after a restart — means no proof: a `PENDING` attempt is
    /// then `UNKNOWN`.
    fn unsent_since(&self, _intent_id: &str) -> Option<i64> {
        None
    }

    /// Whether the account's newest open-orders read shows an order of
    /// `order`'s instrument and side still working that this adapter holds
    /// no broker identity for (FIX-1025 A8): a send whose answer was lost, or
    /// an order placed elsewhere. A new order adding risk on that key waits
    /// until a read names it or shows it gone. The default — a venue that
    /// reads no open orders — is `false`.
    fn working_unheld(&self, _order: &OrderIntent, _now_ns: i64) -> bool {
        false
    }

    /// Asks the broker to cancel what is still working of `record` (in
    /// `PENDING_CANCEL`), sending the request at most once per cancel episode
    /// (`record.revision()`), and answers with what the broker confirmed since.
    fn cancel(&mut self, record: &OrderRecord, now_ns: i64) -> BrokerCancelOutcome;
}

/// What reconciliation established about a `PAPER` order whose send was
/// ambiguous (or whose answer a restart lost): the broker's order identity and
/// what the broker says became of it. Only a **unique** match of the broker's
/// own evidence to the attempt may produce one (`kis_venue`);
/// "no order found" is never one — that is not grounds to send again
/// (`plan/LIVE.md` IN-0024).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerResolution {
    /// The broker's order identity; `None` exactly when the broker refused
    /// the send (`observed` `REJECTED`): no order exists to name.
    pub broker_order_id: Option<stock_position::OrderId>,
    /// The state the broker reports.
    pub observed: stock_domain::execution::OrderState,
    /// What the broker says has filled, in total.
    pub cumulative_filled: stock_domain::numeric::Qty,
    /// The broker's average fill price, when it states one.
    pub avg_fill_price: Option<Price>,
    /// What the broker says it cancelled, in total, when it states it.
    pub cancelled: Option<stock_domain::numeric::Qty>,
    /// The branch the broker forwarded the order to, when the evidence states
    /// it (a daily-order row's `ord_gno_brno`, a notice's branch): kept on an
    /// attempt this resolution moves to `ACCEPTED`.
    pub broker_org_no: Option<String>,
    /// Which evidence named it (for the record), never an account number.
    pub evidence: String,
}

/// Execd → runtime: what one broker account can spend, as the broker last
/// said (`Wire::BrokerCash`). The runner sizes new risk on a paper account
/// from this, never from a figure of its own.
///
/// Absence is structural, never a zero: an account the broker has not
/// answered for carries `orderable_cash: None` and a quality that says why.
/// `valid_until_ns` is execd's statement of how long the answer may be used;
/// past it the runner holds new risk (`NOT_READY`) rather than trust it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerCashObservation {
    /// The internal account label (never the broker account number).
    pub account_id: String,
    /// The account's market.
    pub market: stock_domain::market::MarketId,
    /// The venue that answered (`KIS_PAPER`).
    pub venue: String,
    /// 주문가능현금 — what a new buy may spend now, as the broker stated it.
    pub orderable_cash: Option<Money>,
    /// 예수금 — the cash deposit, when the broker stated it.
    pub deposit: Option<Money>,
    /// When the broker's answer was received (wall ns); `None` before any.
    pub as_of_ns: Option<i64>,
    /// When execd stated this observation (wall ns).
    pub observed_at_ns: i64,
    /// The last instant the runner may use it (wall ns).
    pub valid_until_ns: i64,
    /// The broker TR the orderable figure came from (`VTTC8908R`).
    pub source_tr: String,
    /// `HEALTHY` (fresh), `STALE` (older than the venue's tolerance),
    /// `MISSING` (no answer) — the runner sizes only on `HEALTHY`.
    pub quality: stock_domain::quality::Quality,
    /// Why the quality is not `HEALTHY`, when it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The balance answer the deposit was read from, when one is fresh (no
    /// older than the venue's cash tolerance): its TR, its instant and the
    /// holdings it states. `None` = no fresh balance answer — the account's
    /// holdings are not known (never "none held"). Absent from the frame when
    /// `None`, so an observation without it is the bytes it always was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<BrokerBalanceFacts>,
    /// The account's two broker reads, balance and open orders
    /// ([`BrokerReadStatus`], FIX-1025 A5/D2): what admits the account's new
    /// risk. Absent from the frame when `None` (a venue that reads neither).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads: Option<BrokerReadStatus>,
    /// What today's new risk already takes of the account's daily cap as the venue counts it
    /// at `observed_at_ns`, in the account's currency at its money scale (F25 M3 follow-up): a
    /// live Toss account's daily share is one tally of every live account of its credential
    /// (`live_caps::SharedNewRisk`), so the planner holds its daily room to this, beside its
    /// own count of the account's sends. A day whose tally cannot be stated is `i64::MAX`.
    /// `None` from a venue that keeps no such tally (KIS paper) or cannot state it now (a rate
    /// missing or old); absent from the frame then, so an observation without it is the bytes
    /// it always was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_new_risk_sent: Option<Money>,
}

/// When the account's balance and its open orders last answered, and whether
/// the latest attempt of each answered (FIX-1025 A5). The one rule that
/// admits an account's new risk (D2, [`BrokerReadStatus::fresh_at`]): both
/// read, neither latest attempt failed, the older of the two no older than the
/// venue's freshness bound (`fresh_until_ns`). A sell never reads it: its cap
/// is the broker's holding of the pair less the pair's other lots, while an
/// answer states it ([`BrokerBalanceFacts::holding_qty`], FIX-1025 A10 — the
/// runner's sell ceiling).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerReadStatus {
    /// When the latest balance answer was received (wall ns); `None` before any.
    pub balance_at_ns: Option<i64>,
    /// When the latest open-orders answer (today's order rows) was received;
    /// `None` before any.
    pub orders_at_ns: Option<i64>,
    /// The latest attempt of both reads answered.
    pub ok: bool,
    /// The last instant the pair counts as fresh: the older read plus the
    /// venue's bound (`T_fresh`); `None` while either is missing.
    pub fresh_until_ns: Option<i64>,
}

/// The refusal of new risk on an account whose broker reads are not fresh
/// (FIX-1025 A6, D2; `stock-reasons` registry): the only account-truth gate
/// left on an entry.
pub const BROKER_READ_STALE: &str = "BROKER_READ_STALE";

/// A paper venue's status reason (OVERHAUL-1103): the account read that failed — balance or
/// open orders — with the broker client's own fixed words (TR, HTTP status, `rt_cd`, `msg_cd`,
/// the bounded message with digit runs masked; a transport stage), never a key, token or
/// account number. Stated while the failure stands (the next answer of that read clears it);
/// it is why [`BrokerReadStatus::ok`] is `false`.
pub const BROKER_READ_FAILED: &str = "BROKER_READ_FAILED";

impl BrokerReadStatus {
    /// The status of reads answered at `balance_at_ns` / `orders_at_ns`,
    /// fresh for `fresh_ns` after the older one.
    pub fn new(
        balance_at_ns: Option<i64>,
        orders_at_ns: Option<i64>,
        ok: bool,
        fresh_ns: i64,
    ) -> BrokerReadStatus {
        let fresh_until_ns = balance_at_ns
            .zip(orders_at_ns)
            .map(|(balance, orders)| balance.min(orders).saturating_add(fresh_ns));
        BrokerReadStatus {
            balance_at_ns,
            orders_at_ns,
            ok,
            fresh_until_ns,
        }
    }

    /// Whether the account's new risk is admitted at `now_ns` (D2): both reads
    /// answered at or before `now_ns`, the latest attempts did not fail, and
    /// `now_ns` is inside the freshness bound.
    pub fn fresh_at(&self, now_ns: i64) -> bool {
        self.ok
            && self.balance_at_ns.is_some_and(|at| at <= now_ns)
            && self.orders_at_ns.is_some_and(|at| at <= now_ns)
            && self.fresh_until_ns.is_some_and(|until| now_ns <= until)
    }

    /// Why new risk is refused at `now_ns` (`BROKER_READ_STALE: …`), `None`
    /// when [`Self::fresh_at`].
    pub fn refusal_at(&self, now_ns: i64) -> Option<String> {
        if self.fresh_at(now_ns) {
            return None;
        }
        // A read after the judging instant is out of clock order (OVERHAUL-1103 item 2: judged
        // at a tick's start, a read the tick received later read "−N ms ago"): said so, never
        // an age of zero or below.
        let age = |at: Option<i64>| match at {
            None => "never".to_string(),
            Some(at) if at > now_ns => format!(
                "received {} ms after the judging instant (clock order)",
                at.saturating_sub(now_ns) / 1_000_000
            ),
            Some(at) => format!("{} ms ago", now_ns.saturating_sub(at) / 1_000_000),
        };
        Some(format!(
            "{BROKER_READ_STALE}: balance read {}, open orders read {}{}",
            age(self.balance_at_ns),
            age(self.orders_at_ns),
            if self.ok {
                ""
            } else {
                ", the latest attempt failed"
            }
        ))
    }
}

/// What a broker balance answer said beside the deposit
/// ([`BrokerCashObservation::balance`]): the runner opens a paper account's
/// ledger only on a balance that confirms nothing is held (`plan/LIVE.md`
/// LIVE-13 U5c).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerBalanceFacts {
    /// The broker TR the balance came from (`VTTC8434R`).
    pub source_tr: String,
    /// When the balance answer was received (wall ns).
    pub as_of_ns: i64,
    /// How many instruments the balance holds a positive quantity of;
    /// `None` when a row's quantity is unreadable — never read as zero.
    pub held_instruments: Option<u32>,
    /// 총평가금액 — the broker's own total of the account (KIS 잔고
    /// `tot_evlu_amt`: the deposit net of buys not yet settled plus the
    /// holdings' value), at the account's money scale; `None` when the answer
    /// states none or the venue does not read one (KIS 모의 해외, `[U]`).
    /// What the desk's contest return reads — 예수금 (`dnca_tot_amt`) still
    /// holds a buy until it settles (D+2). Absent from the frame when `None`,
    /// so an observation without it is the bytes it always was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_eval: Option<Money>,
    /// 금일제비용 — the day's commission and tax as the broker states them
    /// (KIS 잔고 `thdt_tlex_amt`, KR), at the account's money scale; `None`
    /// when not stated (KIS 모의 해외 states no fee figure this venue knows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fees_today: Option<Money>,
    /// 금일매수금액 — the day's bought amount (KR `thdt_buy_amt`; US the sum of
    /// today's order rows' `ft_ccld_amt3` of buys, `VTTS3035R`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buy_amount_today: Option<Money>,
    /// 금일매도금액 — the day's sold amount (KR `thdt_sll_amt`; US the sum of
    /// today's order rows' `ft_ccld_amt3` of sells, `VTTS3035R`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sell_amount_today: Option<Money>,
    /// The cash the account's working buy orders hold out of 주문가능현금 (US), at the
    /// account's money scale. KIS 모의 해외 funds the account as orderable USD (its USD
    /// deposit stays 0), so the desk's US 총평가금액 is the holdings' value + orderable cash +
    /// this (정민님 2026-10-27 "왜 미장은 총평가금액이 없냐"). Zero with no working buy in
    /// today's order rows (`VTTS3035R`); with working buys, the account's cash by the day's
    /// flows (the trade date's opening 주문가능현금 + sold − bought − fees by the fee schedule)
    /// less 주문가능현금 — KIS's hold is not their 미체결수량 × 주문단가 (2026-10-29: ~$4,650
    /// less, the total counted it twice), `KisPaperVenue::us_unfilled_buys`. `None` when not
    /// read (KR: the broker states 총평가금액 itself; a read of another day), when working
    /// buys meet no opening cash of the date, or when a figure is unreadable — never a partial
    /// sum. Absent from the frame when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfilled_buy_amount: Option<Money>,
    /// The cash a US session's flows put in the account that 주문가능현금 does not count until
    /// KIS's batch settles the session (US), at the account's money scale — sales' proceeds,
    /// the cash expired and cancelled buys still hold (`KisPaperVenue::us_unsettled_cash`): the
    /// account's cash by the unsettled session's flows (its trade date's opening 주문가능현금 +
    /// sold − bought − fees by the fee schedule) less 주문가능현금 and
    /// [`Self::unfilled_buy_amount`], never below zero; zero once the settle floor of every
    /// session has passed (`composition::us_settle_floor_ns`) — the broker's figures are then
    /// settled. KIS 모의 해외 settles a Friday on Monday: the 10-30 row read 07:50 KST Saturday
    /// had 주문가능현금 30,018.19, Monday's batch made it 36,980.09 (정민님 2026-11-04). `None`
    /// when not read (KR: the broker states 총평가금액 itself), when an unsettled session with
    /// flows has no opening cash on record, or when a figure is unreadable — never a partial sum.
    /// Absent from the frame when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsettled_cash: Option<Money>,
    /// The account-totals block of the answer as the broker wrote it, by KIS
    /// name (US `VTRP6504R` `output3`, `stock_broker_kis::inquiry::UsAccountTotals`):
    /// shown, never computed with — its currency is `[U]`. Absent when empty.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub account_totals: std::collections::BTreeMap<String, String>,
    /// The rows of the same answer holding a quantity (or whose quantity is unreadable), each
    /// as the broker stated it ([`BrokerHoldingFacts`]): the desk shows the account's own
    /// average price and P&L beside the runner's lots. Absent from the frame when empty, so an
    /// observation without them is the bytes it always was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holdings: Vec<BrokerHoldingFacts>,
    /// The instruments execd received a fill of at or after [`Self::as_of_ns`]
    /// (FIX-1025 A10) — execd's half of the guard of [`Self::holding_qty`]: their
    /// rows may not count what has happened since, so no quantity of theirs is
    /// claimed from this answer. A working order alone moves no holding (lead
    /// 2026-10-25), so a send is not listed. Absent when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_after: Vec<String>,
    /// The broker's own fill count of each of execd's orders in the newest
    /// today's-orders read (FIX-1025 A10/E6) — what the runtime confirms its
    /// ledger counts before it takes a holding row as the lot's book. Absent when
    /// no such read is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orders_read: Option<BrokerOrdersRead>,
}

/// One today's-orders read of the account ([`BrokerBalanceFacts::orders_read`]): when it was
/// received and the cumulative fills the broker states of each of execd's orders in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerOrdersRead {
    /// When the orders answer was received (wall ns).
    pub as_of_ns: i64,
    /// Each of execd's orders the answer lists, by intent id: the shares the broker states
    /// filled (`tot_ccld_qty` / `ft_ccld_qty`).
    pub filled: Vec<BrokerOrderFilled>,
}

/// One of execd's orders in a today's-orders read ([`BrokerOrdersRead`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerOrderFilled {
    /// The order's intent id.
    pub intent_id: String,
    /// Its instrument.
    pub instrument_id: String,
    /// The shares the broker states filled.
    pub filled_qty: i64,
}

/// A KIS 모의 US account's 총평가금액, composed from the broker's dollar pieces — the paper
/// overseas answer states no dollar total (정민님 2026-10-27 "왜 미장은 총평가금액이 없냐"): Σ
/// 평가금액 of the balance answer's holding rows (`VTTS3012R`), 주문가능현금 (`VTTS3007R`), the
/// cash working buys hold ([`BrokerBalanceFacts::unfilled_buy_amount`]) and the cash an
/// unsettled session's flows put in the account ([`BrokerBalanceFacts::unsettled_cash`]). The
/// one sum the runner's session row (`composition::lot_notes`) and the desk's live total
/// (`surface_http::runtime::paper`) both state — no second formula. At 주문가능현금's scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsComposedTotal {
    /// The money scale of every figure.
    pub scale: u8,
    /// Σ 평가금액.
    pub held_raw: i64,
    /// 주문가능현금.
    pub orderable_raw: i64,
    /// The working buys' hold.
    pub hold_raw: i64,
    /// The unsettled session's cash beyond 주문가능현금 and the hold.
    pub unsettled_raw: i64,
    /// The account's cash: 주문가능현금 + the hold + the unsettled cash.
    pub cash_raw: i64,
    /// 총평가금액: Σ 평가금액 + the cash.
    pub total_raw: i64,
}

/// A piece [`UsComposedTotal::of`] could not take — never a partial total.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsTotalGap {
    /// No 주문가능현금.
    Orderable,
    /// No working buys' hold stated.
    Hold,
    /// No unsettled cash stated.
    Unsettled,
    /// The answer does not state every holding row's quantity (its count ≠ its rows).
    HeldCount,
    /// A holding row states no exact 평가금액 at the scale (its symbol).
    EvalAmount(String),
    /// The figures are not at one money scale.
    Scale,
    /// A sum overflows.
    Overflow,
}

impl UsComposedTotal {
    /// The total of `balance` with `orderable` (the cash answer's 주문가능현금), or every piece
    /// missing, in this order: 주문가능현금, the hold, the unsettled cash, the rows' count, each
    /// row's 평가금액; a scale or overflow failure alone.
    ///
    /// # Errors
    ///
    /// The missing pieces ([`UsTotalGap`]).
    pub fn of(
        orderable: Option<Money>,
        balance: &BrokerBalanceFacts,
    ) -> std::result::Result<UsComposedTotal, Vec<UsTotalGap>> {
        let mut gaps = Vec::new();
        if orderable.is_none() {
            gaps.push(UsTotalGap::Orderable);
        }
        if balance.unfilled_buy_amount.is_none() {
            gaps.push(UsTotalGap::Hold);
        }
        if balance.unsettled_cash.is_none() {
            gaps.push(UsTotalGap::Unsettled);
        }
        if balance
            .held_instruments
            .and_then(|held| usize::try_from(held).ok())
            != Some(balance.holdings.len())
        {
            gaps.push(UsTotalGap::HeldCount);
        }
        let scale = orderable.map(|money| money.scale());
        let mut held = Some(0_i64);
        for row in &balance.holdings {
            let value = scale.and_then(|scale| {
                row.eval_amount
                    .as_deref()
                    .and_then(stock_broker_kis::value::KisDecimal::parse)
                    .and_then(|value| value.units_at(scale))
            });
            match value {
                Some(value) => held = held.and_then(|sum| sum.checked_add(value)),
                None if scale.is_some() => gaps.push(UsTotalGap::EvalAmount(row.symbol.clone())),
                None => {}
            }
        }
        let (Some(orderable), Some(hold), Some(unsettled)) = (
            orderable,
            balance.unfilled_buy_amount,
            balance.unsettled_cash,
        ) else {
            return Err(gaps);
        };
        if !gaps.is_empty() {
            return Err(gaps);
        }
        let scale = orderable.scale();
        if hold.scale() != scale || unsettled.scale() != scale {
            return Err(vec![UsTotalGap::Scale]);
        }
        let held_raw = held.ok_or_else(|| vec![UsTotalGap::Overflow])?;
        let cash_raw = orderable
            .raw()
            .checked_add(hold.raw())
            .and_then(|cash| cash.checked_add(unsettled.raw()))
            .ok_or_else(|| vec![UsTotalGap::Overflow])?;
        let total_raw = held_raw
            .checked_add(cash_raw)
            .ok_or_else(|| vec![UsTotalGap::Overflow])?;
        Ok(UsComposedTotal {
            scale,
            held_raw,
            orderable_raw: orderable.raw(),
            hold_raw: hold.raw(),
            unsettled_raw: unsettled.raw(),
            cash_raw,
            total_raw,
        })
    }
}

impl BrokerBalanceFacts {
    /// The whole shares this answer states the account holds of `instrument`
    /// (FIX-1025 A10; 정민님 2026-10-25: the broker's holding is the answer),
    /// or `None` when the answer cannot say: execd received a fill of it since
    /// ([`Self::active_after`]), a row of it states no quantity, or — for an
    /// instrument no row names — the rows are not the whole answer (a row whose
    /// code names no single declared instrument, or not every holding restated
    /// as a row). Rows of the instrument are summed; none of a whole answer is
    /// `Some(0)`. The runtime's half of the guard (its own working orders and
    /// orders moved since) is the caller's.
    pub fn holding_qty(&self, instrument: &str) -> Option<i64> {
        self.rows_of(instrument)?
            .into_iter()
            .try_fold(0_i64, |total, row| {
                total.checked_add(i64::try_from(row.qty?).ok()?)
            })
    }

    /// The broker's own market value (평가금액, `evlu_amt` / `ovrs_stck_evlu_amt` —
    /// KRW, and USD on the US account: 2026-10-25 paper answers, MNST 67 × 46.19 =
    /// 3,094.73) of what the account holds of `instrument`, at money `scale`, under
    /// [`Self::holding_qty`]'s guard: `None` when that says nothing, or a row's value
    /// is not stated or not exact at `scale`; zero for a whole answer with none of it.
    pub fn holding_value(
        &self,
        instrument: &str,
        scale: u8,
    ) -> Option<stock_domain::numeric::Money> {
        let raw = self
            .rows_of(instrument)?
            .into_iter()
            .try_fold(0_i64, |total, row| {
                let value =
                    stock_broker_kis::value::KisDecimal::parse(row.eval_amount.as_deref()?)?
                        .units_at(scale)?;
                total.checked_add(value)
            })?;
        stock_domain::numeric::Money::new(raw, scale).ok()
    }

    /// What the broker states the account's holding of `instrument` cost (매입금액,
    /// `pchs_amt` / `frcr_pchs_amt1`, FIX-1025 A10) at money `scale`, under
    /// [`Self::holding_qty`]'s guard: `None` when that says nothing, or a row's amount
    /// is not stated or not exact at `scale`; zero for a whole answer with none of it.
    pub fn holding_cost(
        &self,
        instrument: &str,
        scale: u8,
    ) -> Option<stock_domain::numeric::Money> {
        let raw = self
            .rows_of(instrument)?
            .into_iter()
            .try_fold(0_i64, |total, row| {
                let cost =
                    stock_broker_kis::value::KisDecimal::parse(row.purchase_amount.as_deref()?)?
                        .units_at(scale)?;
                total.checked_add(cost)
            })?;
        stock_domain::numeric::Money::new(raw, scale).ok()
    }

    /// The rows of `instrument` when this answer can state its holding at all
    /// ([`Self::holding_qty`]); empty = a whole answer holding none of it.
    fn rows_of(&self, instrument: &str) -> Option<Vec<&BrokerHoldingFacts>> {
        if self.active_after.iter().any(|active| active == instrument) {
            return None;
        }
        let rows: Vec<&BrokerHoldingFacts> = self
            .holdings
            .iter()
            .filter(|row| row.instrument_id.as_deref() == Some(instrument))
            .collect();
        if rows.is_empty() {
            let whole = self.holdings.iter().all(|row| row.instrument_id.is_some())
                && self
                    .held_instruments
                    .and_then(|held| usize::try_from(held).ok())
                    == Some(self.holdings.len());
            return whole.then_some(rows);
        }
        Some(rows)
    }
}

/// One holding row of a broker balance answer ([`BrokerBalanceFacts::holdings`]), each figure
/// the broker's own decimal text (KIS `VTTC8434R` / `VTTS3012R` `output1`); `None` = the answer
/// did not state it. Nothing here is computed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerHoldingFacts {
    /// The broker's product code (`pdno` / `ovrs_pdno`; a US class share as the broker spells it,
    /// `BRK/B`).
    pub symbol: String,
    /// The runner's instrument the row is of, as execd resolves [`Self::symbol`]
    /// through its declared symbols (the KRX code; the US symbol in KIS spelling,
    /// `BRK.B` = `BRK/B`) — `None` when no declared instrument, or more than one,
    /// has that code (FIX-1025 A10). Absent when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    /// 보유수량 (`hldg_qty` / `ovrs_cblc_qty`).
    pub qty: Option<u64>,
    /// 주문가능수량 (`ord_psbl_qty`): what a sell may still be sent for — the
    /// cap of a sell of the instrument (FIX-1025 A6). Absent when not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orderable_qty: Option<u64>,
    /// 매입평균가격 (`pchs_avg_pric`).
    pub avg_price: Option<String>,
    /// 현재가 (`prpr` / `now_pric2`).
    pub price: Option<String>,
    /// 매입금액 (`pchs_amt` / `frcr_pchs_amt1`).
    pub purchase_amount: Option<String>,
    /// 평가금액 (`evlu_amt` / `ovrs_stck_evlu_amt`).
    pub eval_amount: Option<String>,
    /// 평가손익금액 (`evlu_pfls_amt` / `frcr_evlu_pfls_amt`).
    pub pnl: Option<String>,
    /// 평가손익율, percent (`evlu_pfls_rt`).
    pub pnl_rate_pct: Option<String>,
}

impl BrokerCashObservation {
    /// How many instruments a fresh balance answer holds, when it says
    /// ([`BrokerBalanceFacts::held_instruments`]); `None` = not known.
    pub fn held_instruments(&self) -> Option<u32> {
        self.balance
            .as_ref()
            .and_then(|balance| balance.held_instruments)
    }

    /// Whether this observation states what `held` states, its instants aside (DESK-1101 P3-1):
    /// the same figures, quality, reason, holdings, read outcome and daily tally — a renewal of
    /// the copy the runtime holds, which execd's heartbeat sends every few seconds
    /// (`KisPaperVenue::cash_due`: the runner's copy must not lapse) while the broker keeps
    /// saying the same thing. The instants are when each answer was received, when execd stated
    /// it and until when it may be used (`as_of_ns`, `observed_at_ns`, `valid_until_ns`, the
    /// reads' `balance_at_ns` / `orders_at_ns` / `fresh_until_ns`, the balance's and the orders
    /// read's `as_of_ns`); an instant present on one side and absent on the other is a
    /// difference. Every other field is compared as it is, so a field added later counts as
    /// substance until it is named here.
    pub fn restates(&self, held: &Self) -> bool {
        self.without_instants() == held.without_instants()
    }

    /// [`Self::restates`]' comparand: a copy with every instant at 0 (an absent one stays absent).
    fn without_instants(&self) -> Self {
        let mut bare = self.clone();
        bare.as_of_ns = bare.as_of_ns.map(|_| 0);
        bare.observed_at_ns = 0;
        bare.valid_until_ns = 0;
        if let Some(reads) = bare.reads.as_mut() {
            reads.balance_at_ns = reads.balance_at_ns.map(|_| 0);
            reads.orders_at_ns = reads.orders_at_ns.map(|_| 0);
            reads.fresh_until_ns = reads.fresh_until_ns.map(|_| 0);
        }
        if let Some(balance) = bare.balance.as_mut() {
            balance.as_of_ns = 0;
            if let Some(read) = balance.orders_read.as_mut() {
                read.as_of_ns = 0;
            }
        }
        bare
    }

    /// Whether the runner may size new risk on it at `now_ns`: `HEALTHY`, a
    /// figure present, and `now_ns` inside its validity.
    pub fn usable_at(&self, now_ns: i64) -> bool {
        self.quality == stock_domain::quality::Quality::Healthy
            && self.orderable_cash.is_some()
            && self.as_of_ns.is_some_and(|at| at <= now_ns)
            && now_ns <= self.valid_until_ns
    }

    /// The contract checks a frame must pass: a named account, instants in
    /// order, a figure exactly when the quality claims one.
    pub(crate) fn validate(&self) -> Result<()> {
        let healthy = self.quality == stock_domain::quality::Quality::Healthy;
        if self.account_id.trim().is_empty()
            || self.venue.trim().is_empty()
            || self.source_tr.trim().is_empty()
            || self.observed_at_ns < 0
            || self.valid_until_ns < self.observed_at_ns
            || self
                .as_of_ns
                .is_some_and(|at| at < 0 || at > self.observed_at_ns)
            || healthy && (self.orderable_cash.is_none() || self.as_of_ns.is_none())
            || self.orderable_cash.is_some_and(|cash| cash.raw() < 0)
            || self.deposit.is_some_and(|cash| cash.raw() < 0)
            || self.balance.as_ref().is_some_and(|balance| {
                balance.source_tr.trim().is_empty()
                    || balance.as_of_ns < 0
                    || balance.as_of_ns > self.observed_at_ns
                    || [
                        balance.total_eval,
                        balance.fees_today,
                        balance.buy_amount_today,
                        balance.sell_amount_today,
                    ]
                    .into_iter()
                    .flatten()
                    .any(|figure| figure.raw() < 0)
            })
        {
            return Err(invalid("invalid broker cash observation"));
        }
        Ok(())
    }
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
/// `(scale, [(submitted instant, signed filled quantity)])` ([`live_fills`]).
pub(crate) type LiveFills = (u8, Vec<(i64, i64)>);

/// The fills execd's book holds of `account` and `instrument` from live
/// orders — `(scale, [(submitted instant, signed filled quantity)])`, buys
/// positive, sells negative, each at the finest scale among them (an order
/// with no submission instant counts after every share action, as
/// `book_holding`'s) — the ground on which preflight check 5 lets an order
/// adding no risk, of at most what they hold, go while the account's ON is
/// off or does not read (`stock_execution::ApprovalEvidence::with_live_open_qty`,
/// `AGENTS.md` §2): what is held now, not a buy ever made (safety audit MED),
/// across the pair's share actions (LIVE-12,
/// `DurableExecution::preflight_answer`). `None` when no live order of the
/// pair filled. Read from execd's own `orders`, never from the approval ledger.
pub(crate) fn live_fills(
    conn: &Connection,
    account: &str,
    instrument: &str,
) -> Result<Option<LiveFills>> {
    let mut stmt = conn.prepare(
        "SELECT side, filled_qty_raw, qty_scale, submitted_at_ns FROM orders \
         WHERE account_id=?1 AND instrument_id=?2 AND filled_qty_raw > 0 \
         AND execution_mode IN ('LIMITED_LIVE','PRODUCTION_LIVE')",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![account, instrument], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<i64>>(3)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let Some(scale) = rows.iter().map(|(_, _, scale, _)| *scale).max() else {
        return Ok(None);
    };
    let scale = u8::try_from(scale).map_err(|_| invalid("an order's qty scale is out of range"))?;
    let mut fills = Vec::with_capacity(rows.len());
    for (side, filled, own, submitted) in rows {
        let own = u8::try_from(own).map_err(|_| invalid("an order's qty scale is out of range"))?;
        let factor = 10_i64
            .checked_pow(u32::from(scale - own))
            .ok_or_else(|| invalid("an order's qty scale is out of range"))?;
        let filled = filled
            .checked_mul(factor)
            .ok_or_else(|| invalid("the open quantity overflows"))?;
        let signed = if side == "BUY" { filled } else { -filled };
        fills.push((submitted.unwrap_or(i64::MAX), signed));
    }
    Ok(Some((scale, fills)))
}
/// The pair's broker truth row — its state and when it was observed — or `None` when there is no
/// answer on record.
pub(crate) fn truth_row(
    conn: &Connection,
    account: &str,
    instrument: &str,
) -> Result<Option<(String, i64)>> {
    Ok(conn.query_row("SELECT state, observed_at_ns FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
        rusqlite::params![account,instrument], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// Whether the pair's broker truth row is `MATCHED` and recent at `now`
/// (`stock_features::truth_admits_new_risk`): execd's drive asks the pair's answer first when it
/// is not. It admits or refuses nothing (FIX-1025 D2: the account's broker reads do).
pub(crate) fn fresh(conn: &Connection, account: &str, instrument: &str, now: i64) -> Result<bool> {
    Ok(truth_row(conn, account, instrument)?.is_some_and(|(state, observed_at_ns)| {
        stock_features::truth_admits_new_risk(&state, observed_at_ns, now)
    }))
}
