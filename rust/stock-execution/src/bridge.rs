//! `bridge` — the adapters that join this crate's modules (S8 D ③ W7).
//!
//! # Why this module exists
//!
//! Every other module here was written against the narrowest input it needs:
//! [`mod@crate::preflight`] takes a [`PreflightIntent`] rather than the full
//! [`OrderIntent`], [`crate::reconcile`] takes an [`ExpectedOrder`] rather than
//! the [`OrderRecord`], [`crate::attribution`] takes a [`BrokerFill`] rather
//! than an [`OrderEvent`]. That is what keeps each gate from quietly growing a
//! dependency on a field it does not check — and it leaves exactly one job
//! undone: turning a producer's type into the consumer's view without letting
//! a number change on the way.
//!
//! This module is that job and nothing else. Every function here is a **total
//! field mapping**: it copies, it refuses, it never computes a trading
//! decision, never re-prices, never rounds and never invents a default. No new
//! rule is stated here; a rule that is not in one of the six modules is not in
//! the chain.
//!
//! "Copies" is meant strictly. Where a consumer needs provenance the producer
//! already holds — which strategy intent, which scenario revision, which
//! package build authorized a broker delta — the adapter takes the producer's
//! whole result and reads it, instead of taking the values from the caller.
//! An adapter that accepted them would be a place to substitute them, and a
//! substituted `intent_id` changes the idempotency digest of the same delta
//! (`GPT-AUTO-CHECK-8c-0004` P0-1).
//!
//! # What is deliberately absent
//!
//! There is no `run()`, no `submit()`, no end-to-end function. Sequencing the
//! chain, persisting between steps and talking to a broker belong to
//! `stock-runtime`/`stock-execd`; an orchestration helper here would be a
//! second, untested copy of that sequencing.
//!
//! # Arguments that look like they should be derivable
//!
//! Three inputs are parameters rather than fields read off the producer,
//! because the producer genuinely does not carry them:
//!
//! | parameter | why it cannot be derived |
//! |---|---|
//! | `execution_mode` | a property of the running profile (`SHADOW` vs `PRODUCTION_LIVE`), not of the intent — the same intent replays under a different mode |
//! | `market` | [`stock_domain::instrument::InstrumentId`] is an opaque validated string with no venue in it; the [`crate::netting::AccountKey`] is where KR/US lives, so a caller coming from netting passes `order.account.market()` |
//! | `purpose` | [`stock_position::Purpose`] is the position layer's word for *why* (ADD / REDUCE / EXIT / PROTECTIVE_EXIT). [`OrderIntent`] carries a side and a scenario pin, not a purpose, and inferring "SELL ⇒ exit" would hand a protective-exit carve-out to every sell (`crate::preflight` checks 1, 3, 4 and 8 read `purpose`) |
//! | `intent_revision` | the fourth input of the idempotency key (`IMP-CODE-RULES` §7). It is the runtime's retry counter and is not stored on the record |
//! | `expected_at_ns` | reconciliation's lag budget needs the instant our record last moved, and nothing in this crate reads a clock (`IMP-CODE-RULES` §4) |

use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Qty;
use stock_position::{OrderId, Purpose, Side};

use crate::attribution::BrokerFill;
use crate::error::ExecutionError;
use crate::idempotency::IdempotencyKey;
use crate::netting::{BrokerOrder, IntentId, NettingResult};
use crate::order::{
    OrderEvent, OrderIntent, OrderKind, OrderRecord, PackagePin, ScenarioPin, TimeInForce,
};
use crate::preflight::{PositionTruth, PreflightIntent, PreflightOrderKind};
use crate::reconcile::{ExpectedOrder, FillProgress, OrderKey, OwnershipReport};

/// Carries a foreign module's refusal across without losing its wording.
///
/// The bridge speaks one error type so a caller wiring four modules together
/// handles one `Result`, and the originating message is kept verbatim rather
/// than collapsed onto a code that means something else.
fn carried(field: &str, err: impl core::fmt::Display) -> ExecutionError {
    ExecutionError::invalid_field(field, &err.to_string())
}

// ── kind ─────────────────────────────────────────────────────────────────────

/// The 1:1 view [`mod@crate::preflight`] takes of an order kind.
///
/// [`PreflightOrderKind`] exists so the gate compiles without the order module;
/// it is the same two words, so the mapping is total in both directions and
/// carries no policy.
impl From<OrderKind> for PreflightOrderKind {
    fn from(kind: OrderKind) -> PreflightOrderKind {
        match kind {
            OrderKind::Limit => PreflightOrderKind::Limit,
            OrderKind::Market => PreflightOrderKind::Market,
        }
    }
}

/// The same mapping read backwards, so a permit can be logged against the
/// order's own vocabulary without a second `match` at the call site.
impl From<PreflightOrderKind> for OrderKind {
    fn from(kind: PreflightOrderKind) -> OrderKind {
        match kind {
            PreflightOrderKind::Limit => OrderKind::Limit,
            PreflightOrderKind::Market => OrderKind::Market,
        }
    }
}

// ── netting → order ──────────────────────────────────────────────────────────

impl OrderIntent {
    /// Builds the intent for the one broker order netting produced.
    ///
    /// This is the seam of `STRATEGY.md` §14 "Intent Netting": *n* strategy
    /// intents collapse to at most one [`BrokerOrder`], and that delta becomes
    /// exactly one [`OrderIntent`]. Quantity, side, limit, account and
    /// instrument are copied; nothing is re-derived.
    ///
    /// # Provenance is bound, not supplied
    ///
    /// The whole [`NettingResult`] is the argument, not a bag of ids. Three
    /// things follow, and together they are the fix for
    /// `GPT-AUTO-CHECK-8c-0004` P0-1:
    ///
    /// 1. `order` must **be** `result.broker_delta` — same account, instrument,
    ///    side, quantity and limit. Otherwise the pins would describe one delta
    ///    while the broker is asked for another.
    /// 2. `submit_as` must name a row of `result.executed_allocation`: an
    ///    intent that actually carries part of this delta. An intent that was
    ///    fully netted internally, an intent from another batch, or an invented
    ///    id is [`ExecutionError::UnboundProvenance`]. `intent_id` is an input
    ///    to the idempotency digest, so a delta re-bound to a different carrier
    ///    on replay would submit under a second key and the duplicate-submit
    ///    guard would be blind to it.
    /// 3. `scenario_pin`, `package_pin` and `entry_decision_id` are **read off
    ///    that row's [`crate::netting::ExecutedAllocation::pin`]**. There is no
    ///    parameter for them, so the persisted audit trail can only name the
    ///    strategy state that authorized the delta.
    ///
    /// When several intents carry the delta, any one of them is a legitimate
    /// carrier; [`NettingResult::submit_identity`] is the deterministic choice
    /// for a caller with no preference.
    ///
    /// `kind` follows the limit 1:1 — a delta that carries a limit is a `LIMIT`
    /// order, one that does not is `MARKET`. That is the same rule
    /// [`crate::netting::net_intents`] documents on the producing side ("`None`
    /// means the execution layer chooses"), so the two never disagree; it is
    /// also why `kind` is not a parameter, which would let a caller ask for a
    /// `MARKET` order while holding a limit the strategies agreed on.
    ///
    /// `idempotency_key` is derived here rather than passed in, from the
    /// account and instrument of this very order — the alternative is a caller
    /// deriving it from one tuple and submitting another.
    ///
    /// # Errors
    ///
    /// [`ExecutionError::UnboundProvenance`] when the batch produced no delta,
    /// when `order` is not that delta, or when `submit_as` carries none of it.
    /// [`ExecutionError`] when the netted order does not satisfy
    /// [`OrderIntent::new`], or when the carrier's pin does not satisfy
    /// [`ScenarioPin::new`]/[`PackagePin::new`] — a blank scenario id or a
    /// package hash that is not 64 lower-case hex characters is refused here
    /// rather than written into an order record.
    pub fn from_broker_order(
        order: &BrokerOrder,
        result: &NettingResult,
        submit_as: &IntentId,
        intent_revision: u32,
        expected_position_revision: u64,
        tif: TimeInForce,
    ) -> Result<OrderIntent, ExecutionError> {
        let Some(delta) = result.broker_delta.as_ref() else {
            return Err(ExecutionError::UnboundProvenance {
                intent_id: submit_as.as_str().to_string(),
                reason: "the netted batch produced no broker order",
            });
        };
        if delta != order {
            return Err(ExecutionError::UnboundProvenance {
                intent_id: submit_as.as_str().to_string(),
                reason: "the order handed in is not this batch's broker delta",
            });
        }
        let Some(carrier) = result
            .executed_allocation
            .iter()
            .find(|row| row.intent_id == *submit_as)
        else {
            return Err(ExecutionError::UnboundProvenance {
                intent_id: submit_as.as_str().to_string(),
                reason: "names no executed allocation carrying this delta",
            });
        };

        let kind = match order.limit {
            Some(_) => OrderKind::Limit,
            None => OrderKind::Market,
        };
        let idempotency_key = IdempotencyKey::derive(
            order.account.account_id(),
            &order.instrument_id,
            submit_as.as_str(),
            intent_revision,
        )?;
        let scenario_pin = ScenarioPin::new(
            carrier.pin.scenario_id.as_str(),
            carrier.pin.scenario_revision,
        )?;
        let package_pin = PackagePin::new(
            carrier.pin.strategy_package_id.as_str(),
            carrier.pin.package_hash.as_str(),
        )?;
        OrderIntent::new(
            submit_as.as_str(),
            idempotency_key,
            order.account.account_id(),
            order.instrument_id.clone(),
            order.side,
            kind,
            tif,
            order.qty,
            order.limit,
            expected_position_revision,
            scenario_pin,
            package_pin,
            carrier.pin.entry_decision_id.as_str(),
        )
    }
}

// ── order → preflight ────────────────────────────────────────────────────────

impl PreflightIntent {
    /// Narrows a full [`OrderIntent`] to the view the gate checks.
    ///
    /// Seven fields cross unchanged (`intent_id`, `account_id`, `instrument`,
    /// `side`, `kind`, `qty`, `limit_price`, `expected_position_revision`); the
    /// idempotency key, the scenario pin, the package pin, the entry decision
    /// id and the time-in-force stay behind, which is the whole point of the
    /// narrow view — no check may start depending on provenance
    /// (`crate::preflight` module docs).
    ///
    /// `market`, `purpose` and `execution_mode` are arguments; see the module
    /// docs for why none of the three can be read off the intent.
    ///
    /// # Errors
    ///
    /// [`ExecutionError::InvalidField`] carrying the [`crate::preflight::PreflightDeny`]
    /// text. Only [`crate::preflight::DenyReason::MalformedIntent`] is
    /// reachable from a validated [`OrderIntent`] — the ids are already
    /// non-blank and a `MARKET` order already cannot carry a limit — so this is
    /// a guard against a future divergence between the two constructors, not a
    /// path a caller is expected to hit.
    pub fn from_order_intent(
        intent: &OrderIntent,
        market: MarketId,
        purpose: Purpose,
        execution_mode: ExecutionMode,
    ) -> Result<PreflightIntent, ExecutionError> {
        PreflightIntent::new(
            intent.intent_id(),
            intent.account_id(),
            market,
            intent.instrument_id().clone(),
            intent.side(),
            purpose,
            intent.kind().into(),
            intent.qty(),
            intent.limit_price(),
            intent.expected_position_revision(),
            execution_mode,
        )
        .map_err(|deny| carried("preflight_intent", deny))
    }
}

// ── reconcile → preflight ────────────────────────────────────────────────────

impl PositionTruth {
    /// Reads one instrument's row out of an [`OwnershipReport`] as the value
    /// the gate checks.
    ///
    /// This adapter is the direction rule made mechanical: [`mod@crate::preflight`]
    /// never names [`OwnershipReport`], [`crate::reconcile`] never names
    /// [`PositionTruth`], and the only place the two meet is here. Both answers
    /// are read off the reconciler's own predicates —
    /// [`OwnershipReport::blocked`] (which is
    /// [`crate::reconcile::OwnershipStatus::blocks_new_entry`]) and
    /// [`crate::reconcile::OwnershipStatus::protective_exit_allowed`] — so no
    /// classification is restated here.
    ///
    /// # An instrument the report does not mention
    ///
    /// [`crate::reconcile::classify_holdings`] emits a row per broker holding
    /// and per local lot, so a name with neither is simply absent. That is a
    /// flat position, not missing evidence: it is not blocked and there is
    /// nothing held to protect. Treating absence as a refusal would block every
    /// first entry the bot ever makes; treating it as *missing* truth
    /// ([`preflight`](crate::preflight::preflight)'s `None`) would do the same.
    ///
    /// `reconcile_state` is left `None` — this report is about holdings, not
    /// about open orders. A caller that also ran
    /// [`crate::reconcile::classify`] folds its findings to the worst state for
    /// this instrument and attaches it with
    /// [`PositionTruth::with_reconcile`].
    ///
    /// `as_of_ns` is a parameter for the same reason every other clock in this
    /// crate is: nothing here reads one (`IMP-CODE-RULES` §4). It is the
    /// instant the reconciliation pass that produced `report` ran.
    ///
    /// # Errors
    ///
    /// [`ExecutionError::InvalidField`] carrying the
    /// [`crate::preflight::PreflightDeny`] text, when the pair of answers is
    /// one [`PositionTruth::new`] refuses. No [`OwnershipReport`] produced by
    /// [`crate::reconcile::classify_holdings`] can reach it — the three
    /// statuses map onto the three legal pairs — so this is a guard against the
    /// two predicates drifting apart, not a path a caller is expected to hit.
    pub fn from_ownership(
        report: &OwnershipReport,
        instrument: &InstrumentId,
        as_of_ns: i64,
    ) -> Result<PositionTruth, ExecutionError> {
        let ownership_blocked = report.blocked().contains(&instrument);
        let protective_allowed = report
            .holdings
            .iter()
            .find(|holding| holding.instrument == *instrument)
            .is_none_or(|holding| holding.status.protective_exit_allowed());
        PositionTruth::new(ownership_blocked, protective_allowed, None, as_of_ns)
            .map_err(|deny| carried("position_truth", deny))
    }
}

// ── order → attribution ──────────────────────────────────────────────────────

impl BrokerFill {
    /// Re-states one [`OrderEvent::Fill`] as the attribution ledger's input.
    ///
    /// Both ledgers must see the *same* execution. The order FSM books a fill
    /// from [`OrderEvent::Fill`] and the `VIRTUAL_FILL_ALLOCATION` rows of
    /// `STRATEGY.md` §14 are built from a [`BrokerFill`]; if the two were
    /// filled in separately, a fee typed twice or a price rounded once would
    /// put the position book and the attribution book on different numbers
    /// with nothing to catch it. So `fill_id`, `qty`, `price` and `fee` are
    /// copied from the one event, not re-supplied.
    ///
    /// `order_id` and `side` are arguments because the event does not carry
    /// them: the FSM knows them from the record it is being applied to
    /// ([`OrderRecord::order_id`], [`OrderIntent::side`]), and passing them
    /// keeps this adapter usable from a broker tape reader that has not built
    /// a record yet.
    ///
    /// # Errors
    ///
    /// [`ExecutionError::Refused`] for any event that is not a fill. There is
    /// no "empty fill" fallback: an event with no execution in it must not
    /// reach a ledger whose rows are all executions.
    pub fn from_fill_event(
        event: &OrderEvent,
        order_id: &OrderId,
        side: Side,
    ) -> Result<BrokerFill, ExecutionError> {
        let OrderEvent::Fill {
            fill_id,
            qty,
            price,
            fee,
        } = event
        else {
            return Err(ExecutionError::Refused(format!(
                "only OrderEvent::Fill carries a broker fill; this event asks for {}",
                event.attempted_state().code()
            )));
        };
        Ok(BrokerFill {
            fill_id: fill_id.clone(),
            order_id: order_id.clone(),
            side,
            qty: *qty,
            price: *price,
            fee: *fee,
        })
    }
}

// ── order → reconcile ────────────────────────────────────────────────────────

impl ExpectedOrder {
    /// Turns an [`OrderRecord`] into the `EXPECTED_STATE` reconciliation
    /// compares against broker truth.
    ///
    /// # The one field that is not a copy
    ///
    /// The record keeps three quantities —
    /// `cumulative_filled + remaining + cancelled == submitted_qty` — while
    /// [`FillProgress`] keeps two. The adapter passes
    /// **`remaining + cancelled`** as the reconciler's `remaining`, so that
    /// [`FillProgress::order_qty_raw`] equals [`OrderRecord::submitted_qty`].
    ///
    /// That is the reading the reconciler's own contract asks for:
    ///
    /// * [`FillProgress::order_qty_raw`] is documented as "the size of the
    ///   order as this side sees it", and the size of an order does not shrink
    ///   because part of it was cancelled;
    /// * [`crate::reconcile::classify`] uses `order_qty_raw` only as a **size
    ///   bound** — `reported > order_qty` is
    ///   [`crate::reconcile::MismatchCause::QtyOverOrder`], and the terminal
    ///   shape guard asks whether a broker `FILLED` landed on the order's size.
    ///   Passing the post-cancel remainder would make a 100-share order whose
    ///   unfilled 60 was cancelled report "broker filled 100 > ordered 40" — a
    ///   false statement that also hides the real finding, which is that a
    ///   locally terminal order is contradicted by broker truth
    ///   ([`crate::reconcile::MismatchCause::TerminalContradiction`]);
    /// * nothing in [`crate::reconcile`] reads an expected order's `remaining`
    ///   on its own, so no other judgement changes. (The one `remaining == 0`
    ///   check there is in `BrokerOrderView::new`, which validates the
    ///   *broker's* observation, not ours.)
    ///
    /// # Errors
    ///
    /// [`ExecutionError`] when the record's intent id is not a usable
    /// [`IntentId`], when `remaining + cancelled` leaves `i64`, or when
    /// [`FillProgress::new`]/[`ExpectedOrder::new`] refuse. A well-formed
    /// record cannot produce any of these; the record's own
    /// `cumulative_filled + remaining + cancelled == submitted_qty` invariant
    /// already bounds the sum.
    pub fn from_record(
        record: &OrderRecord,
        intent_revision: u32,
        expected_at_ns: i64,
    ) -> Result<ExpectedOrder, ExecutionError> {
        let intent = record.intent();
        let intent_id = IntentId::new(intent.intent_id())
            .map_err(|err| carried("expected_order.intent_id", err))?;
        let key = OrderKey::new(
            Some(intent_id),
            record.order_id().cloned(),
            intent.instrument_id().clone(),
            intent.side(),
        );

        let open_raw = record
            .remaining()
            .raw()
            .checked_add(record.cancelled().raw())
            .ok_or(ExecutionError::Overflow("expected_order.remaining"))?;
        let progress = FillProgress::new(record.cumulative_filled(), Qty::new(open_raw, 0)?)
            .map_err(|err| carried("expected_order.progress", err))?;

        ExpectedOrder::new(
            key,
            record.state(),
            progress,
            intent_revision,
            expected_at_ns,
        )
        .map_err(|err| carried("expected_order", err))
    }
}
