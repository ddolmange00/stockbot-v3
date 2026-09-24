//! The Shadow execution adapter — the first non-test implementation of
//! [`ExecutionAdapter`] (`plan/impl/IMP-80-SHADOW.md` §2, §3, §9, §10).
//!
//! `IMP-80` §2 requires Shadow to travel the *same* path as live and to replace
//! only the physical boundary. [`ExecutionAdapter`] has no submit method at all,
//! so there is nothing here to gate: this adapter observes, builds the payload a
//! live adapter would send, and prices the order against a counterfactual book.
//! [`DurableExecution::drive`](crate::service::HostService::drive_execution)
//! persists the would-submit row before `simulate` is ever reached and returns
//! early in [`ExecutionMode::LiveDryRun`](stock_domain::exec_mode::ExecutionMode),
//! so the payload and the fill are separately observable.
//!
//! # The four methods
//!
//! | method | input it is given | what it produces |
//! |---|---|---|
//! | `preflight` | the handoff and the host's instant | the four [`PreflightInput`] observations, projected from one [`MarketSnapshot`] |
//! | `build_payload` | the [`OrderIntent`] | the KIS `order-cash` request, field for field |
//! | `simulate` | execd's [`OrderRecord`] | the REALISTIC arm as [`OrderEvent`]s, with all three arms kept as [`ArmResults`] |
//! | `cancel` | execd's [`OrderRecord`] in `PENDING_CANCEL` | the venue's fills execd has not recorded, then `CancelAck` for whatever is still working |
//!
//! # One observation, two projections
//!
//! Preflight and the fill model need different views of the same instant: a
//! [`PreflightQuote`] with an as-of clock and a quality, and a [`MarketPoint`]
//! with displayed sizes, a session phase and the impact hints. A
//! [`MarketSnapshot`] is the single datum both are derived from, so the gate and
//! the fill can never be told two different stories about one instant
//! (`IMP-CODE-RULES.md` §5: an adapter normalizes, it does not decide).
//!
//! Nothing is filled in. A tape with no point at or before the host's instant is
//! a refusal, not an empty book; a `STALE` or `MISSING` quality travels into
//! [`MarketState`] unchanged and preflight denies on it
//! (`DenyReason::MARKET_QUALITY_NOT_HEALTHY`), which is the deny this adapter
//! exists to produce rather than to paper over.
//!
//! # Determinism
//!
//! No clock, no randomness, no interior mutability beyond the recorded
//! observations. Every instant comes from the host (`preflight`'s `now_ns`,
//! recorded once per intent and reused by `simulate` on every retry) or from the
//! tape. A fill identity is
//! `sha256(intent_id, arm, sequence)` under length framing, so the same inputs
//! produce byte-identical events and one payload hash.
//!
//! # Where the three arms live
//!
//! `execution_shadow_results` (execd, schema generation 5) is the authority for
//! the `IMP-80` §13 triple: `DurableExecution::drive` writes all three rows —
//! with the submission instant and a digest of the tape they were priced on —
//! before the headline arm's fills enter the ledger as `OrderEvent`s.
//! [`ShadowExecutionAdapter::arms`] is a projection of those rows for this
//! process, and [`ShadowExecutionAdapter::restore`] is how a restarted process
//! gets it back from `HostService::shadow_results`. `OrderEvent` still carries no
//! arm, so the headline arm's fills are what the order FSM and the position
//! ledger see; the other two arms are read from the table alone.
//!
//! # What is still a gap
//!
//! * **US routing.** [`build_payload`](ShadowExecutionAdapter::build_payload)
//!   refuses a non-KR order: the overseas `order` body needs `OVRS_EXCG_CD`,
//!   which no value in this workspace supplies.
//! * **TIF.** The KR `order-cash` body has no time-in-force field and the
//!   `ORD_DVSN` canon maps only LIMIT and MARKET, so a non-`DAY` order is
//!   refused rather than mapped to a code that cannot be sourced.
//! * **Producers.** Every observation below is injected. The market tape, the
//!   capital snapshot and the venue symbol are all later slices' work.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_execution::{
    Arm, BrokerSnapshot, CapitalAccountSnapshot, FeeSchedule, FillContext, FillIntent, FillModel,
    FillOutcome, IdealFillModel, InstrumentStatus, MarketPath, MarketPoint, MarketState,
    ModelVersions, OrderEvent, OrderIntent, OrderKind, OrderRecord, PreflightQuote,
    RealisticFillModel, Remainder, SessionPhase, ShadowTradeResult, StaleThresholds, StressProfile,
    StressedFillModel, TimeInForce, reduce_order,
};
use stock_position::{FillId, KillState, Side};

use super::{
    ExecutionAdapter, IntentHandoff, ObservationScope, ObservedFill, ObservedOrder, PreflightInput,
    ReconcileObservation,
};

/// The KR `order-cash` endpoint this adapter builds a body for.
///
/// Sourced from `stockbot/execution/brokers/kis_order_client.py` `_ORDER_CASH_PATH`,
/// which is the only order payload canon in this repository. That module states
/// its own field names are documentation-sourced and not live-confirmed, so
/// every name below is `[U]` until one real order confirms the shapes.
pub const KIS_ORDER_CASH_PATH: &str = "/uapi/domestic-stock/v1/trading/order-cash";

/// `ORD_DVSN` for a limit order (`kis_order_client.py` `_ORD_DVSN`).
pub const KIS_ORD_DVSN_LIMIT: &str = "00";

/// `ORD_DVSN` for a market order (`kis_order_client.py` `_ORD_DVSN`).
pub const KIS_ORD_DVSN_MARKET: &str = "01";

/// `ORD_UNPR` a market order carries (`kis_order_client.py`: "market order:
/// price field is `0`").
const KIS_MARKET_PRICE: &str = "0";

/// The most events one simulated order may produce.
///
/// `DurableExecution::drive` refuses an adapter response longer than sixteen,
/// so the adapter refuses first and says which order it was rather than letting
/// the chain report an anonymous overflow.
const MAX_EVENTS: usize = 16;

fn refuse(field: &str, reason: impl Into<String>) -> DomainError {
    DomainError::InvalidField {
        field: field.to_string(),
        reason: reason.into(),
    }
}

// ────────────────────────────────────────────────────────────── observations

/// One instant of market evidence, as the shadow venue was handed it.
///
/// Wraps a [`MarketPoint`] rather than restating bid/ask/last/volume/session:
/// the fill models already own that vocabulary, and a second copy would let the
/// gate and the fill disagree about one instant. The extra axis is the
/// **observation quality** — the quality of the market-data lane as a whole,
/// which [`MarketState`] reads and which a quote's own
/// [`Quality`](stock_domain::quality::Quality) does not answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketSnapshot {
    point: MarketPoint,
    quality: Quality,
}

impl MarketSnapshot {
    /// Records one observation.
    pub const fn new(point: MarketPoint, quality: Quality) -> MarketSnapshot {
        MarketSnapshot { point, quality }
    }

    /// The evidence, in the fill models' own vocabulary.
    pub const fn point(&self) -> MarketPoint {
        self.point
    }

    /// Quality of the market-data lane at this instant.
    pub const fn quality(&self) -> Quality {
        self.quality
    }

    /// When this evidence was observed (ns since unix epoch).
    pub const fn at_ns(&self) -> i64 {
        self.point.at_ns()
    }
}

/// What the broker last said about one account.
///
/// The capital figures and the quality of the answer travel together: a
/// snapshot whose provenance is `STALE` is still the snapshot, and preflight,
/// not this adapter, decides what that costs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountObservation {
    snapshot: CapitalAccountSnapshot,
    truth: Quality,
}

impl AccountObservation {
    /// Records the broker's answer and how good it was.
    pub const fn new(snapshot: CapitalAccountSnapshot, truth: Quality) -> AccountObservation {
        AccountObservation { snapshot, truth }
    }

    /// The capital figures.
    pub const fn snapshot(&self) -> &CapitalAccountSnapshot {
        &self.snapshot
    }

    /// Quality of the broker's account truth.
    pub const fn truth(&self) -> Quality {
        self.truth
    }
}

/// The account axes of the KR `order-cash` body that no [`OrderIntent`] carries.
///
/// `CANO` and `ACNT_PRDT_CD` are broker account identity. This adapter never
/// derives them from the domain `account_id`, and a Shadow deployment states
/// the non-secret shadow book identity here: the live adapter is where a real
/// account number belongs (`.claude/rules/security.md`, "비밀 출력 금지").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KrOrderRouting {
    cano: String,
    account_product_code: String,
    tr_id_buy: String,
    tr_id_sell: String,
}

impl KrOrderRouting {
    /// Builds the routing, refusing a blank field.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a blank value: a payload keyed by a
    /// blank account is not a payload a live run could be compared against.
    pub fn new(
        cano: impl Into<String>,
        account_product_code: impl Into<String>,
        tr_id_buy: impl Into<String>,
        tr_id_sell: impl Into<String>,
    ) -> Result<KrOrderRouting, DomainError> {
        let routing = KrOrderRouting {
            cano: cano.into(),
            account_product_code: account_product_code.into(),
            tr_id_buy: tr_id_buy.into(),
            tr_id_sell: tr_id_sell.into(),
        };
        for (field, value) in [
            ("routing.cano", &routing.cano),
            (
                "routing.account_product_code",
                &routing.account_product_code,
            ),
            ("routing.tr_id_buy", &routing.tr_id_buy),
            ("routing.tr_id_sell", &routing.tr_id_sell),
        ] {
            if value.trim().is_empty() {
                return Err(refuse(field, "must not be blank"));
            }
        }
        Ok(routing)
    }

    /// `tr_id` header for this side.
    fn tr_id(&self, side: Side) -> &str {
        match side {
            Side::Buy => &self.tr_id_buy,
            Side::Sell => &self.tr_id_sell,
        }
    }
}

// ────────────────────────────────────────────────────────────── venue profile

/// Everything about the simulated venue that is a declared input.
///
/// No field has a default. `STRATEGY.md` §15 forbids adopting an unverified
/// number, and a compiled-in latency or stress level would become the figure
/// every promotion decision was silently made against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShadowVenue {
    fees: FeeSchedule,
    stress: StressProfile,
    versions: ModelVersions,
    stale: StaleThresholds,
    routing: KrOrderRouting,
    decision_latency_ns: i64,
    submit_latency_ns: i64,
    session_end_ns: i64,
    lot_size: i64,
}

impl ShadowVenue {
    /// Declares the venue.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a negative latency or a lot size below
    /// one share — the broker lot grid has no default, exactly as
    /// [`BrokerSnapshot::new`] states.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        fees: FeeSchedule,
        stress: StressProfile,
        versions: ModelVersions,
        stale: StaleThresholds,
        routing: KrOrderRouting,
        decision_latency_ns: i64,
        submit_latency_ns: i64,
        session_end_ns: i64,
        lot_size: i64,
    ) -> Result<ShadowVenue, DomainError> {
        for (field, value) in [
            ("venue.decision_latency_ns", decision_latency_ns),
            ("venue.submit_latency_ns", submit_latency_ns),
        ] {
            if value < 0 {
                return Err(refuse(field, format!("must be >= 0, got {value}")));
            }
        }
        if lot_size < 1 {
            return Err(refuse(
                "venue.lot_size",
                format!("must be >= 1 share, got {lot_size}"),
            ));
        }
        Ok(ShadowVenue {
            fees,
            stress,
            versions,
            stale,
            routing,
            decision_latency_ns,
            submit_latency_ns,
            session_end_ns,
            lot_size,
        })
    }

    /// Market whose cost schedule and tick grid this venue runs.
    pub const fn market(&self) -> MarketId {
        self.fees.market()
    }
}

// ────────────────────────────────────────────────────────────── arm results

/// The `IMP-80` §9 triple for one order, with the evidence it was priced on.
///
/// All three are produced or none is: a Shadow result missing an arm is not a
/// three-arm result, and `STRATEGY.md` §11 separates decision quality from
/// execution quality by reading them together.
///
/// The two extra axes are what make the triple durable evidence rather than a
/// number: the instant the fill models were handed, and a digest of the whole
/// tape they priced against. Both are written to `execution_shadow_results` with
/// the three results and come back with them, so this value is exactly what a
/// restarted process can restore (`ShadowExecutionAdapter::restore`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArmResults {
    ideal: ShadowTradeResult,
    realistic: ShadowTradeResult,
    stressed: ShadowTradeResult,
    simulated_at_ns: i64,
    market_path_hash: String,
}

impl ArmResults {
    /// Rebuilds a triple from its three durable rows.
    ///
    /// `arms` is in [`Arm::ALL`] order and every entry must carry the arm of its
    /// slot and the same `intent_id`: three rows that disagree on the intent are
    /// three different orders, not one triple, and a row filed under the wrong
    /// arm would make the headline the wrong simulation.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] when an arm is out of slot, the three
    /// results name different intents, the instant is negative or the tape
    /// digest is not a 64-character hash.
    pub(crate) fn restore(
        arms: [ShadowTradeResult; 3],
        simulated_at_ns: i64,
        market_path_hash: String,
    ) -> Result<ArmResults, DomainError> {
        for (slot, result) in Arm::ALL.iter().zip(arms.iter()) {
            if result.arm() != *slot {
                return Err(refuse(
                    "shadow_results.arm",
                    format!(
                        "a {} row is filed under {}",
                        result.arm().code(),
                        slot.code()
                    ),
                ));
            }
            if result.intent_id() != arms[0].intent_id() {
                return Err(refuse(
                    "shadow_results.intent_id",
                    format!(
                        "{} and {} are different orders",
                        arms[0].intent_id(),
                        result.intent_id()
                    ),
                ));
            }
        }
        if simulated_at_ns < 0 {
            return Err(refuse(
                "shadow_results.simulated_at_ns",
                format!("must be >= 0, got {simulated_at_ns}"),
            ));
        }
        if market_path_hash.len() != 64 {
            return Err(refuse(
                "shadow_results.market_path_hash",
                format!("must be a 64-character digest, got {market_path_hash:?}"),
            ));
        }
        let [ideal, realistic, stressed] = arms;
        Ok(ArmResults {
            ideal,
            realistic,
            stressed,
            simulated_at_ns,
            market_path_hash,
        })
    }

    /// The order all three arms price.
    pub fn intent_id(&self) -> &str {
        self.realistic.intent_id()
    }

    /// The instant the three arms were priced at — the submission instant
    /// `preflight` recorded for this intent.
    pub const fn simulated_at_ns(&self) -> i64 {
        self.simulated_at_ns
    }

    /// `sha256` over the [`MarketPath`] all three arms were priced on.
    pub fn market_path_hash(&self) -> &str {
        &self.market_path_hash
    }

    /// The result of one arm.
    pub const fn get(&self, arm: Arm) -> &ShadowTradeResult {
        match arm {
            Arm::Ideal => &self.ideal,
            Arm::Realistic => &self.realistic,
            Arm::Stressed => &self.stressed,
        }
    }

    /// The arm whose fills became [`OrderEvent`]s (`IMP-80` §9: the promotion
    /// headline is REALISTIC together with STRESSED, and REALISTIC is the one a
    /// position can be booked from).
    pub const fn headline(&self) -> &ShadowTradeResult {
        &self.realistic
    }

    /// All three, in [`Arm::ALL`] order.
    pub const fn all(&self) -> [&ShadowTradeResult; 3] {
        [&self.ideal, &self.realistic, &self.stressed]
    }
}

/// The venue's own mirror of one order: execd's record replayed through the
/// same reducer, plus the fills this adapter said happened.
#[derive(Clone, Debug)]
struct SimulatedOrder {
    account_id: String,
    instrument: InstrumentId,
    record: OrderRecord,
    fills: Vec<ObservedFill>,
}

// ────────────────────────────────────────────────────────────── the adapter

/// A counterfactual venue that answers the four [`ExecutionAdapter`] questions.
pub struct ShadowExecutionAdapter {
    venue: ShadowVenue,
    kill: KillState,
    accounts: BTreeMap<String, AccountObservation>,
    symbols: BTreeMap<String, VenueSymbol>,
    tapes: BTreeMap<String, Vec<MarketSnapshot>>,
    submissions: BTreeMap<String, i64>,
    arms: BTreeMap<String, ArmResults>,
    book: BTreeMap<String, SimulatedOrder>,
    observations: u32,
}

impl ShadowExecutionAdapter {
    /// Builds the adapter around a declared venue. It starts with no market
    /// evidence, no account answer and no symbol: every one of them is observed.
    pub fn new(venue: ShadowVenue) -> ShadowExecutionAdapter {
        ShadowExecutionAdapter {
            venue,
            kill: KillState::Clear,
            accounts: BTreeMap::new(),
            symbols: BTreeMap::new(),
            tapes: BTreeMap::new(),
            submissions: BTreeMap::new(),
            arms: BTreeMap::new(),
            book: BTreeMap::new(),
            observations: 0,
        }
    }

    /// Latches the kill switch this venue answers under. The latch itself is
    /// the host's, not the adapter's; this is how it is handed over.
    pub const fn set_kill(&mut self, kill: KillState) {
        self.kill = kill;
    }

    /// Records the broker's answer for one account.
    pub fn observe_account(&mut self, observation: AccountObservation) {
        self.accounts
            .insert(observation.snapshot().account_id().to_string(), observation);
    }

    /// Declares the venue ticker one instrument trades under.
    ///
    /// [`InstrumentId`] is an opaque canonical id by contract, so `PDNO` is
    /// never parsed out of it.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] when the symbol's market is not the
    /// venue's.
    pub fn declare_symbol(
        &mut self,
        instrument: &InstrumentId,
        symbol: VenueSymbol,
    ) -> Result<(), DomainError> {
        if symbol.market() != self.venue.market() {
            return Err(refuse(
                "symbol.market",
                format!(
                    "{} is a {} symbol; this venue trades {}",
                    symbol.symbol(),
                    symbol.market().code(),
                    self.venue.market().code()
                ),
            ));
        }
        self.symbols.insert(instrument.as_str().to_string(), symbol);
        Ok(())
    }

    /// Appends one market observation for `instrument`.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] when the instant does not advance: a tape
    /// that repeats or goes backwards makes the fill order depend on insertion
    /// order, which [`MarketPath`] refuses for the same reason.
    pub fn observe_market(
        &mut self,
        instrument: &InstrumentId,
        snapshot: MarketSnapshot,
    ) -> Result<(), DomainError> {
        let tape = self
            .tapes
            .entry(instrument.as_str().to_string())
            .or_default();
        if let Some(last) = tape.last()
            && last.at_ns() >= snapshot.at_ns()
        {
            return Err(refuse(
                "market_snapshot.at_ns",
                format!("{} does not advance on {}", snapshot.at_ns(), last.at_ns()),
            ));
        }
        tape.push(snapshot);
        Ok(())
    }

    /// The three arms of one simulated order, as this process projects them.
    ///
    /// [`None`] before `simulate` ran, and after a restart until
    /// [`ShadowExecutionAdapter::restore`] has seated the durable rows back:
    /// `execution_shadow_results` is the authority, not this map.
    pub fn arms(&self, intent_id: &str) -> Option<&ArmResults> {
        self.arms.get(intent_id)
    }

    /// Seats one durable triple back into this adapter's projection.
    ///
    /// The instant travels with it: [`ArmResults::simulated_at_ns`] *is* the
    /// submission instant `preflight` recorded, so a restored adapter re-prices a
    /// re-driven order against the same instant the stored arms were priced at
    /// rather than refusing it as never preflighted.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] when this process already holds a different
    /// triple, or a different submission instant, for that intent — two answers
    /// for one simulation is the contradiction the durable table exists to
    /// prevent, and it is not resolved by overwriting one of them.
    pub fn restore(&mut self, arms: ArmResults) -> Result<(), DomainError> {
        let intent_id = arms.intent_id().to_string();
        if let Some(held) = self.arms.get(&intent_id)
            && held != &arms
        {
            return Err(refuse(
                "shadow_results.restore",
                format!("{intent_id} already holds a different three-arm result"),
            ));
        }
        if let Some(held) = self.submissions.get(&intent_id)
            && *held != arms.simulated_at_ns()
        {
            return Err(refuse(
                "shadow_results.simulated_at_ns",
                format!(
                    "{intent_id} was submitted at {held}, not {}",
                    arms.simulated_at_ns()
                ),
            ));
        }
        self.submissions
            .insert(intent_id.clone(), arms.simulated_at_ns());
        self.arms.insert(intent_id, arms);
        Ok(())
    }

    /// The instant this adapter recorded as the order's submission.
    pub fn submitted_at_ns(&self, intent_id: &str) -> Option<i64> {
        self.submissions.get(intent_id).copied()
    }

    /// Broker truth for one account and instrument, as this venue knows it.
    ///
    /// The scope is always [`ObservationScope::AllOrders`]: the simulated ledger
    /// *is* the whole truth for this instrument, so an order absent from this
    /// listing is genuinely absent from the book, and the chain is entitled to
    /// judge absence as divergence rather than as an open-order listing's
    /// ordinary silence.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a negative validity window or an
    /// unrepresentable net quantity.
    pub fn observe(
        &mut self,
        account_id: &str,
        instrument: &InstrumentId,
        observed_at_ns: i64,
        valid_for_ns: i64,
    ) -> Result<ReconcileObservation, DomainError> {
        if valid_for_ns < 0 {
            return Err(refuse(
                "observation.valid_for_ns",
                format!("must be >= 0, got {valid_for_ns}"),
            ));
        }
        let valid_until_ns = observed_at_ns
            .checked_add(valid_for_ns)
            .ok_or_else(|| refuse("observation.valid_until_ns", "instant left i64"))?;

        let mut orders = Vec::new();
        let mut net = 0_i64;
        for simulated in self.book.values() {
            if simulated.account_id != account_id || &simulated.instrument != instrument {
                continue;
            }
            let record = &simulated.record;
            net = match record.intent().side() {
                Side::Buy => net.checked_add(record.cumulative_filled().raw()),
                Side::Sell => net.checked_sub(record.cumulative_filled().raw()),
            }
            .ok_or_else(|| refuse("observation.position_qty", "net quantity left i64"))?;
            // Before submission the broker knows nothing about the order, so it
            // is not part of what the listing enumerates.
            if matches!(record.state(), OrderState::Intent | OrderState::Preflight) {
                continue;
            }
            let broker_order_id = record.order_id().cloned().ok_or_else(|| {
                refuse("observation.broker_order_id", "submitted order has no id")
            })?;
            orders.push(ObservedOrder {
                intent_id: record.intent().intent_id().to_string(),
                broker_order_id,
                state: record.state(),
                cumulative_filled: record.cumulative_filled(),
                cancelled: record.cancelled(),
                avg_fill_price: record.avg_fill_price(),
                fills: simulated.fills.clone(),
            });
        }

        self.observations = self
            .observations
            .checked_add(1)
            .ok_or_else(|| refuse("observation.observation_id", "counter exhausted"))?;
        Ok(ReconcileObservation {
            observation_id: format!(
                "shadow-obs:{account_id}:{}:{:04}",
                instrument.as_str(),
                self.observations
            ),
            account_id: account_id.to_string(),
            instrument_id: instrument.clone(),
            observed_at_ns,
            valid_until_ns,
            position_qty: Some(Qty::new(net, 0)?),
            orders,
            scope: ObservationScope::AllOrders,
        })
    }

    /// The latest observation at or before `now_ns`, or a refusal.
    fn snapshot_at(
        &self,
        instrument: &InstrumentId,
        now_ns: i64,
    ) -> Result<MarketSnapshot, DomainError> {
        self.tapes
            .get(instrument.as_str())
            .and_then(|tape| {
                tape.iter()
                    .rev()
                    .find(|snapshot| snapshot.at_ns() <= now_ns)
                    .copied()
            })
            .ok_or_else(|| {
                refuse(
                    "market_snapshot",
                    format!(
                        "no observation at or before {now_ns} for {}",
                        instrument.as_str()
                    ),
                )
            })
    }

    /// The whole tape for `instrument`, as a [`MarketPath`].
    fn path(&self, instrument: &InstrumentId) -> Result<MarketPath, DomainError> {
        let points: Vec<MarketPoint> = self
            .tapes
            .get(instrument.as_str())
            .map(|tape| tape.iter().map(MarketSnapshot::point).collect())
            .unwrap_or_default();
        MarketPath::new(points).map_err(|error| refuse("market_path", error.to_string()))
    }

    /// The account answer this order is priced against.
    fn account(&self, account_id: &str) -> Result<&AccountObservation, DomainError> {
        self.accounts.get(account_id).ok_or_else(|| {
            refuse(
                "account_observation",
                format!("no capital snapshot for {account_id}"),
            )
        })
    }
}

/// What a session phase means to the broker gate.
///
/// Two axes, because preflight asks two questions and they are not the same
/// one. `session_open` is "is the continuous book matching": a pre-open, an
/// auction call and a closed market all answer no, and check 6 denies with
/// `SESSION_CLOSED`. `instrument_status` is "has the exchange suspended this
/// name": a halt, a KRX 변동성완화장치 interruption and a price-limit lock all
/// answer yes, and check 7 denies with `INSTRUMENT_HALTED`.
const fn broker_view(session: SessionPhase) -> (bool, InstrumentStatus) {
    if session.is_suspended() {
        return (true, InstrumentStatus::Halted);
    }
    (session.is_continuous(), InstrumentStatus::Tradable)
}

/// `sha256` over every field of every point on `path`.
///
/// The input-determinism witness `execution_shadow_results.market_path_hash`
/// carries: the three arms are a pure function of this tape, the intent and the
/// venue, so two runs that stored different results were given different tapes,
/// and a stored result whose hash no longer reproduces was priced on evidence
/// that has since changed.
///
/// Written out field by field because [`MarketPath`] has no serde shape — its
/// constructor is the only way in, on purpose — and a `Debug` rendering is not a
/// contract. Every optional field contributes an **empty** part when it is
/// absent, which length framing keeps distinct from any present value including
/// `0`: a missing volume hint and a zero volume hint are different facts
/// (project principle D).
fn market_path_digest(path: &MarketPath) -> String {
    let blank = String::new;
    let mut parts: Vec<String> = Vec::new();
    for point in path.points() {
        parts.push(point.at_ns().to_string());
        parts.push(point.session().code().to_string());
        match point.quote() {
            Some(quote) => parts.extend([
                quote.bid().raw().to_string(),
                quote.ask().raw().to_string(),
                quote.ask().scale().to_string(),
                quote.bid_size().raw().to_string(),
                quote.ask_size().raw().to_string(),
                quote.quality().code().to_string(),
            ]),
            None => parts.extend([blank(), blank(), blank(), blank(), blank(), blank()]),
        }
        match point.trade() {
            Some(trade) => parts.extend([
                trade.price().raw().to_string(),
                trade.price().scale().to_string(),
                trade.size().raw().to_string(),
                trade.origin().code().to_string(),
            ]),
            None => parts.extend([blank(), blank(), blank(), blank()]),
        }
        match point.auction_price() {
            Some(price) => parts.extend([price.raw().to_string(), price.scale().to_string()]),
            None => parts.extend([blank(), blank()]),
        }
        parts.push(
            point
                .volume_hint()
                .map_or_else(blank, |hint| hint.raw().to_string()),
        );
        parts.push(
            point
                .volatility_hint()
                .map_or_else(blank, |hint| hint.get().to_string()),
        );
    }
    let framed: Vec<&str> = parts.iter().map(String::as_str).collect();
    framed_digest(&framed)
}

/// `sha256` over length-framed parts, so no two different tuples can produce
/// one identity by concatenation.
fn framed_digest(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.len().to_string().as_bytes());
        hasher.update(b":");
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// Re-expresses `value` at `scale`, rounding **up** when digits must be dropped.
///
/// The durable account arithmetic (`execution_accounts`, `open_positions`) adds
/// raw fee integers at the account's own money scale, while
/// [`FeeSchedule::fill_fee`] returns the exact fee at the wider rate scale.
/// Rounding up is the conservative direction — a Shadow P&L is never flattered
/// by a truncated fee — and the exact figure is what [`ShadowTradeResult`]
/// keeps. The real per-fill rounding a broker applies is `STRATEGY.md` §15 U7,
/// unmeasured: this is a stated convention, not a measurement.
fn fee_at_scale(value: Money, scale: u8) -> Result<Money, DomainError> {
    if value.scale() <= scale {
        return value.normalize_to(scale);
    }
    let factor = 10_i64
        .checked_pow(u32::from(value.scale() - scale))
        .ok_or(DomainError::NumericOverflow)?;
    value
        .round_to_tick(factor, RoundMode::Up)?
        .normalize_to(scale)
}

/// Renders a fixed-point price the way the KIS body states it.
///
/// KR order prices are whole 원, so a fractional scale is refused rather than
/// rounded: a payload that quietly re-priced the order is not the payload a
/// live run would be compared against.
fn kis_price(price: Price) -> Result<String, DomainError> {
    if price.scale() != 0 {
        return Err(refuse(
            "payload.ORD_UNPR",
            format!(
                "KR order price must be whole 원, got scale {}",
                price.scale()
            ),
        ));
    }
    Ok(price.raw().to_string())
}

impl ShadowExecutionAdapter {
    /// Prices `order` on all three arms and records them.
    fn evaluate_arms(
        &mut self,
        order: &OrderRecord,
        submitted_at_ns: i64,
    ) -> Result<FillOutcome, DomainError> {
        let intent = order.intent();
        let instrument = intent.instrument_id();
        let path = self.path(instrument)?;
        let fill_intent = FillIntent::from((intent, submitted_at_ns));
        // `OrderIntent` carries no strategy deadline, so the DAY session end is
        // the only deadline this contract can state (`IMP-80` §7).
        let ctx = FillContext::new(
            self.venue.decision_latency_ns,
            self.venue.submit_latency_ns,
            self.venue.fees.clone(),
            self.venue.session_end_ns,
            None,
        )
        .map_err(|error| refuse("fill_context", error.to_string()))?;

        let ideal = IdealFillModel::new().evaluate(&fill_intent, &path, &ctx);
        let realistic = RealisticFillModel::new().evaluate(&fill_intent, &path, &ctx);
        let stressed =
            StressedFillModel::new(self.venue.stress).evaluate(&fill_intent, &path, &ctx);

        let evidence = vec![
            format!(
                "market_path:{}:{}..{}:{}",
                instrument.as_str(),
                path.points().first().map_or(0, |point| point.at_ns()),
                path.last_at_ns(),
                path.points().len()
            ),
            format!("order:{}", intent.intent_id()),
        ];
        let mut results = Vec::with_capacity(3);
        let mut headline = None;
        for outcome in [ideal, realistic, stressed] {
            let outcome = outcome.map_err(|error| refuse("fill_model", error.to_string()))?;
            let result = ShadowTradeResult::from_outcome(
                &outcome,
                &fill_intent,
                intent.entry_decision_id(),
                intent.intent_id(),
                &self.venue.versions,
                &path,
                evidence.clone(),
            )
            .map_err(|error| refuse("shadow_result", error.to_string()))?;
            if result.arm() == Arm::Realistic {
                headline = Some(outcome);
            }
            results.push(result);
        }
        let mut results = results.into_iter();
        let (Some(ideal), Some(realistic), Some(stressed), Some(headline)) =
            (results.next(), results.next(), results.next(), headline)
        else {
            return Err(refuse("shadow_result", "three arms did not all report"));
        };
        self.arms.insert(
            intent.intent_id().to_string(),
            ArmResults {
                ideal,
                realistic,
                stressed,
                simulated_at_ns: submitted_at_ns,
                market_path_hash: market_path_digest(&path),
            },
        );
        Ok(headline)
    }

    /// Turns the headline outcome into the events execd will apply.
    fn events_for(
        &self,
        order: &OrderRecord,
        outcome: &FillOutcome,
    ) -> Result<Vec<OrderEvent>, DomainError> {
        let intent = order.intent();
        let money_scale = self
            .account(intent.account_id())?
            .snapshot()
            .cash_available()
            .scale();

        let mut events = Vec::new();
        if order.state() == OrderState::Submitted {
            events.push(OrderEvent::Ack);
        }
        let mut filled = 0_i64;
        for (sequence, fill) in outcome.fills().iter().enumerate() {
            filled = filled
                .checked_add(fill.qty().raw())
                .ok_or_else(|| refuse("simulated_fill.qty", "quantity left i64"))?;
            let fill_id = FillId::new(framed_digest(&[
                intent.intent_id(),
                Arm::Realistic.code(),
                &sequence.to_string(),
            ]))
            .map_err(|error| refuse("simulated_fill.fill_id", error.to_string()))?;
            events.push(OrderEvent::Fill {
                fill_id,
                qty: fill.qty(),
                price: fill.price(),
                fee: fee_at_scale(fill.fee(), money_scale)?,
            });
        }

        // `OrderState` has no `EXPIRED`: an expiry is the venue killing the
        // remainder, which the ledger states as a cancel. The cause travels on
        // the arm result's `Remainder`, not on the order event.
        if let Remainder::Cancelled(_) = outcome.remainder() {
            let remaining = order
                .remaining()
                .raw()
                .checked_sub(filled)
                .ok_or_else(|| refuse("cancel.cancelled_qty", "remainder left i64"))?;
            events.push(OrderEvent::CancelRequested);
            events.push(OrderEvent::CancelAck {
                cancelled_qty: Qty::new(remaining, 0)?,
            });
        }

        if events.len() > MAX_EVENTS {
            return Err(refuse(
                "simulated_events",
                format!(
                    "{} produced {} events, more than the bounded batch of {MAX_EVENTS}",
                    intent.intent_id(),
                    events.len()
                ),
            ));
        }
        Ok(events)
    }

    /// Replays the emitted events onto the venue's own mirror of the order, so
    /// [`ShadowExecutionAdapter::observe`] answers from the same reducer execd
    /// runs rather than from a second, hand-written state machine.
    ///
    /// The fills the venue already reported for this order stay on the mirror:
    /// a later answer (a cancel) adds to them, it does not restate the order's
    /// history, and an order listed without the fills behind its cumulative
    /// would never reconcile.
    fn mirror(&mut self, order: &OrderRecord, events: &[OrderEvent]) -> Result<(), DomainError> {
        let mut record = order.clone();
        let mut fills = self
            .book
            .get(order.intent().intent_id())
            .map(|simulated| simulated.fills.clone())
            .unwrap_or_default();
        for event in events {
            if let OrderEvent::Fill {
                fill_id,
                qty,
                price,
                fee,
            } = event
                && !fills.iter().any(|fill| &fill.fill_id == fill_id)
            {
                fills.push(ObservedFill {
                    fill_id: fill_id.clone(),
                    qty: *qty,
                    price: *price,
                    fee: *fee,
                });
            }
            record = reduce_order(&record, event)
                .map_err(|error| refuse("simulated_order", error.to_string()))?
                .next;
        }
        let intent = record.intent();
        self.book.insert(
            intent.intent_id().to_string(),
            SimulatedOrder {
                account_id: intent.account_id().to_string(),
                instrument: intent.instrument_id().clone(),
                record,
                fills,
            },
        );
        Ok(())
    }

    /// The headline arm of `order`, priced on the tape up to `now_ns` from the
    /// instant it was submitted.
    ///
    /// No point after `now_ns` is read, and of the points before the submission
    /// only the last one is kept — all the walk reads there is the last touch
    /// the order could have seen. A fill's identity is its sequence among the
    /// fills of this walk, and the walk is causal, so the fills of a shorter
    /// tape are the leading fills of a longer one: a fill the venue reported
    /// before is reported under the same id again.
    fn headline_through(
        &self,
        order: &OrderRecord,
        submitted_at_ns: i64,
        now_ns: i64,
    ) -> Result<FillOutcome, DomainError> {
        let intent = order.intent();
        let tape = self
            .tapes
            .get(intent.instrument_id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let end = tape.partition_point(|snapshot| snapshot.at_ns() <= now_ns);
        let start = tape[..end]
            .partition_point(|snapshot| snapshot.at_ns() < submitted_at_ns)
            .saturating_sub(1);
        let points: Vec<MarketPoint> = tape[start..end].iter().map(MarketSnapshot::point).collect();
        let path =
            MarketPath::new(points).map_err(|error| refuse("market_path", error.to_string()))?;
        let ctx = FillContext::new(
            self.venue.decision_latency_ns,
            self.venue.submit_latency_ns,
            self.venue.fees.clone(),
            self.venue.session_end_ns,
            None,
        )
        .map_err(|error| refuse("fill_context", error.to_string()))?;
        RealisticFillModel::new()
            .evaluate(&FillIntent::from((intent, submitted_at_ns)), &path, &ctx)
            .map_err(|error| refuse("fill_model", error.to_string()))
    }

    /// What `outcome` says that `order` does not hold yet: the fills it lacks,
    /// in venue order, then — when the outcome cancelled the remainder and every
    /// lacking fill fits in this batch — `CancelRequested` and `CancelAck` for
    /// exactly what is working after them. A batch never exceeds the chain's
    /// bound; fills that do not fit are the next poll's news.
    fn news_for(
        &self,
        order: &OrderRecord,
        outcome: &FillOutcome,
    ) -> Result<Vec<OrderEvent>, DomainError> {
        let intent = order.intent();
        let money_scale = self
            .account(intent.account_id())?
            .snapshot()
            .cash_available()
            .scale();
        let mut events = Vec::new();
        let mut fresh = 0_i64;
        let mut complete = true;
        for (sequence, fill) in outcome.fills().iter().enumerate() {
            let fill_id = FillId::new(framed_digest(&[
                intent.intent_id(),
                Arm::Realistic.code(),
                &sequence.to_string(),
            ]))
            .map_err(|error| refuse("simulated_fill.fill_id", error.to_string()))?;
            if order.fills().contains(&fill_id) {
                continue;
            }
            if events.len() + 2 >= MAX_EVENTS {
                complete = false;
                break;
            }
            fresh = fresh
                .checked_add(fill.qty().raw())
                .ok_or_else(|| refuse("simulated_fill.qty", "quantity left i64"))?;
            events.push(OrderEvent::Fill {
                fill_id,
                qty: fill.qty(),
                price: fill.price(),
                fee: fee_at_scale(fill.fee(), money_scale)?,
            });
        }
        let remaining = order
            .remaining()
            .raw()
            .checked_sub(fresh)
            .filter(|left| *left >= 0)
            .ok_or_else(|| refuse("progress.fills", "the venue filled more than was working"))?;
        if complete && remaining > 0 && matches!(outcome.remainder(), Remainder::Cancelled(_)) {
            events.push(OrderEvent::CancelRequested);
            events.push(OrderEvent::CancelAck {
                cancelled_qty: Qty::new(remaining, 0)?,
            });
        }
        Ok(events)
    }

    /// Seats one of execd's durable records into this venue's book — how a
    /// restarted venue learns what it had been holding
    /// (`HostService::execution_orders`), so that its `ALL_ORDERS` answer names
    /// every order again.
    ///
    /// An order with no broker order id never reached the venue and is not
    /// seated. An order execd lost track of (`UNKNOWN_RECOVERY`) is re-derived
    /// from its submission when this venue knows that instant (its three-arm
    /// result was restored): the answer is what the venue would have said had
    /// it never been interrupted, priced on the tape up to `now_ns`. Without the
    /// instant the venue never answered for it, and it is not seated. Every
    /// other order is seated as execd recorded it, with the fills its ledger
    /// names. An order already in the book is left as it is.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a fill whose fee the ledger never
    /// learned, or a record the reducer refuses to rebuild.
    pub fn restore_order(&mut self, record: &OrderRecord, now_ns: i64) -> Result<(), DomainError> {
        let intent = record.intent();
        let Some(order_id) = record.order_id() else {
            return Ok(());
        };
        if self.book.contains_key(intent.intent_id()) {
            return Ok(());
        }
        if record.state() == OrderState::UnknownRecovery {
            let Some(submitted_at_ns) = self.submissions.get(intent.intent_id()).copied() else {
                return Ok(());
            };
            let rebuild = |record: &OrderRecord, event: OrderEvent| {
                reduce_order(record, &event)
                    .map(|transition| transition.next)
                    .map_err(|error| refuse("restore_order", error.to_string()))
            };
            let opened = OrderRecord::new(intent.clone())
                .map_err(|error| refuse("restore_order", error.to_string()))?;
            let submitted = rebuild(
                &rebuild(&opened, OrderEvent::PreflightPassed)?,
                OrderEvent::Submitted {
                    order_id: order_id.clone(),
                },
            )?;
            let headline = self.headline_through(&submitted, submitted_at_ns, now_ns)?;
            let events = self.events_for(&submitted, &headline)?;
            return self.mirror(&submitted, &events);
        }
        let mut fills = Vec::with_capacity(record.fills().len());
        for fill_id in record.fills().ids() {
            let facts = record
                .fills()
                .get(fill_id)
                .ok_or_else(|| refuse("restore_order.fills", "a listed fill has no facts"))?;
            fills.push(ObservedFill {
                fill_id: fill_id.clone(),
                qty: facts.qty(),
                price: facts.price(),
                fee: facts
                    .fee()
                    .ok_or_else(|| refuse("restore_order.fee", "a fill whose fee is unknown"))?,
            });
        }
        self.book.insert(
            intent.intent_id().to_string(),
            SimulatedOrder {
                account_id: intent.account_id().to_string(),
                instrument: intent.instrument_id().clone(),
                record: record.clone(),
                fills,
            },
        );
        Ok(())
    }
}

impl ExecutionAdapter for ShadowExecutionAdapter {
    fn preflight(
        &mut self,
        handoff: &IntentHandoff,
        now_ns: i64,
    ) -> std::result::Result<PreflightInput, String> {
        let order = &handoff.order;
        let market = handoff.account().market();
        if market != self.venue.market() {
            return Err(refuse(
                "venue.market",
                format!(
                    "order is {} and this venue trades {}",
                    market.code(),
                    self.venue.market().code()
                ),
            )
            .to_string());
        }
        let observed = self
            .account(order.account_id())
            .map_err(|error| error.to_string())?
            .clone();
        let snapshot = self
            .snapshot_at(order.instrument_id(), now_ns)
            .map_err(|error| error.to_string())?;
        let (session_open, instrument_status) = broker_view(snapshot.point().session());

        let broker = BrokerSnapshot::new(
            observed.truth(),
            session_open,
            // The simulated venue has no outage of its own; a broker that cannot
            // take orders is a live-adapter observation.
            true,
            instrument_status,
            self.venue.lot_size,
            snapshot.at_ns(),
        )
        .map_err(|deny| deny.to_string())?;
        let quote = match snapshot.point().quote() {
            None => None,
            Some(book) => Some(
                PreflightQuote::new(
                    book.bid(),
                    book.ask(),
                    book.bid_size(),
                    book.ask_size(),
                    snapshot.at_ns(),
                    book.quality(),
                )
                .map_err(|deny| deny.to_string())?,
            ),
        };

        // The first instant this order was handed to the venue is the one every
        // later retry prices against: a resubmission after a crash must produce
        // the same fills, not fills against a later book.
        self.submissions
            .entry(order.intent_id().to_string())
            .or_insert(now_ns);

        Ok(PreflightInput {
            broker,
            market: MarketState::new(
                snapshot.quality(),
                snapshot.at_ns(),
                self.kill,
                self.venue.stale,
            ),
            quote,
            account: observed.snapshot().clone(),
        })
    }

    fn build_payload(&mut self, order: &OrderIntent) -> std::result::Result<Value, String> {
        let build = || -> Result<Value, DomainError> {
            if self.venue.market() != MarketId::Kr {
                return Err(refuse(
                    "payload.market",
                    "only the KR order-cash body has a field canon in this repository; \
                     the overseas body needs an OVRS_EXCG_CD no value here supplies",
                ));
            }
            if order.tif() != TimeInForce::Day {
                return Err(refuse(
                    "payload.tif",
                    format!(
                        "the KR order-cash body carries no time-in-force field and ORD_DVSN \
                         has no sourced code for {}",
                        order.tif().code()
                    ),
                ));
            }
            let at_ns = self
                .submissions
                .get(order.intent_id())
                .copied()
                .ok_or_else(|| {
                    refuse(
                        "payload.submitted_at_ns",
                        format!("{} was never preflighted", order.intent_id()),
                    )
                })?;
            let symbol = self
                .symbols
                .get(order.instrument_id().as_str())
                .ok_or_else(|| {
                    refuse(
                        "payload.PDNO",
                        format!("no venue symbol for {}", order.instrument_id().as_str()),
                    )
                })?;
            if !symbol.is_valid_at(at_ns) {
                return Err(refuse(
                    "payload.PDNO",
                    format!("{} is not the ticker at {at_ns}", symbol.symbol()),
                ));
            }
            if order.qty().scale() != 0 {
                return Err(refuse(
                    "payload.ORD_QTY",
                    format!("must be whole shares, got scale {}", order.qty().scale()),
                ));
            }
            let (division, price) = match (order.kind(), order.limit_price()) {
                (OrderKind::Limit, Some(limit)) => (KIS_ORD_DVSN_LIMIT, kis_price(limit)?),
                (OrderKind::Limit, None) => {
                    return Err(refuse(
                        "payload.ORD_UNPR",
                        "a LIMIT order has no limit price",
                    ));
                }
                (OrderKind::Market, _) => (KIS_ORD_DVSN_MARKET, KIS_MARKET_PRICE.to_string()),
            };
            Ok(json!({
                "path": KIS_ORDER_CASH_PATH,
                "method": "POST",
                "tr_id": self.venue.routing.tr_id(order.side()),
                "body": {
                    "CANO": self.venue.routing.cano,
                    "ACNT_PRDT_CD": self.venue.routing.account_product_code,
                    "PDNO": symbol.symbol(),
                    "ORD_DVSN": division,
                    "ORD_QTY": order.qty().raw().to_string(),
                    "ORD_UNPR": price,
                },
            }))
        };
        build().map_err(|error| error.to_string())
    }

    fn simulate(&mut self, order: &OrderRecord) -> std::result::Result<Vec<OrderEvent>, String> {
        let mut run = || -> Result<Vec<OrderEvent>, DomainError> {
            let submitted_at_ns = self
                .submissions
                .get(order.intent().intent_id())
                .copied()
                .ok_or_else(|| {
                    refuse(
                        "simulate.submitted_at_ns",
                        format!("{} was never preflighted", order.intent().intent_id()),
                    )
                })?;
            let headline = self.evaluate_arms(order, submitted_at_ns)?;
            let events = self.events_for(order, &headline)?;
            self.mirror(order, &events)?;
            Ok(events)
        };
        run().map_err(|error| error.to_string())
    }

    /// The counterfactual venue decides an order's fills once, at submission
    /// (`simulate`), so its book holds exactly the fills it already reported. A
    /// cancel of a working order therefore acknowledges the whole remainder.
    ///
    /// Answered from the venue's own book, not from execd's record: a fill the
    /// venue holds and execd has not yet recorded is stated first — the broker
    /// telling execd the order traded — and only what is still unfilled after
    /// it is acknowledged. An order the venue had filled completely is refused
    /// by exactly that statement (no `CancelAck` at all). A restarted adapter
    /// has no book: execd's durable record is then the venue's whole knowledge
    /// of the order, since every fill `simulate` produced was recorded there.
    fn cancel(&mut self, order: &OrderRecord) -> std::result::Result<Vec<OrderEvent>, String> {
        let mut answer = || -> Result<Vec<OrderEvent>, DomainError> {
            let mut events = Vec::new();
            let mut remaining = order.remaining().raw();
            if let Some(venue) = self.book.get(order.intent().intent_id()) {
                for fill in &venue.fills {
                    if order.fills().contains(&fill.fill_id) {
                        continue;
                    }
                    remaining = remaining
                        .checked_sub(fill.qty.raw())
                        .filter(|left| *left >= 0)
                        .ok_or_else(|| {
                            refuse("cancel.remaining", "the venue filled more than was working")
                        })?;
                    events.push(OrderEvent::Fill {
                        fill_id: fill.fill_id.clone(),
                        qty: fill.qty,
                        price: fill.price,
                        fee: fill.fee,
                    });
                }
            }
            if remaining > 0 {
                events.push(OrderEvent::CancelAck {
                    cancelled_qty: Qty::new(remaining, 0)?,
                });
            }
            self.mirror(order, &events)?;
            Ok(events)
        };
        answer().map_err(|error| error.to_string())
    }

    /// Re-prices a working order on the tape as it stands at `now_ns` and
    /// answers with what execd's record lacks: the venue decides fills as the
    /// market reaches them, never ahead of it. The three-arm result stays the
    /// one `simulate` wrote — the durable table is its authority — and only the
    /// headline arm is walked here.
    fn progress(
        &mut self,
        order: &OrderRecord,
        now_ns: i64,
    ) -> std::result::Result<Vec<OrderEvent>, String> {
        let mut answer = || -> Result<Vec<OrderEvent>, DomainError> {
            let submitted_at_ns = self
                .submissions
                .get(order.intent().intent_id())
                .copied()
                .ok_or_else(|| {
                    refuse(
                        "progress.submitted_at_ns",
                        format!(
                            "{} was never submitted to this venue",
                            order.intent().intent_id()
                        ),
                    )
                })?;
            let headline = self.headline_through(order, submitted_at_ns, now_ns)?;
            let events = self.news_for(order, &headline)?;
            self.mirror(order, &events)?;
            Ok(events)
        };
        answer().map_err(|error| error.to_string())
    }

    fn shadow_results(&self, intent_id: &str) -> Option<&ArmResults> {
        self.arms(intent_id)
    }
}
