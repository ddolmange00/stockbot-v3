//! Intent netting — many strategy intents, one broker order.
//!
//! Source: `STRATEGY.md` §14 "Intent Netting \[목표\]" and
//! `plan/impl/IMP-40-LIFECYCLE.md` §15. The pipeline is
//! `전략 intents → Position Coordinator(lot owner) → 계좌 Capital Brain →
//! Intent Netter → Execution`; this module is the netter and nothing else. It
//! is a pure function: no broker, no clock, no filesystem
//! (`IMP-CODE-RULES` §4).
//!
//! # The two attribution layers
//!
//! `STRATEGY.md` §14 keeps intent and execution apart, because collapsing them
//! invents turnover and fees that never happened:
//!
//! * [`NettingResult::intent_attribution`] — `INTENT_ATTRIBUTION`. Every
//!   strategy's original request, at full size, unchanged by netting.
//! * [`NettingResult::executed_allocation`] — `EXECUTED_ALLOCATION`. The share
//!   of the **broker delta** each intent actually carries. Only these rows may
//!   ever receive a fill ([`crate::attribution`]).
//! * [`NettingResult::internal_netted`] — `INTERNAL_NETTED`. The buy/sell
//!   quantity that cancelled inside the account. Broker fee is **zero** and no
//!   fill allocation is ever produced for it: a virtual +20/−30 recorded as a
//!   real fill would fabricate turnover and cost.
//!
//! Economic books are attribution, not broker partitions. All intents for one
//! account × instrument offset together, including AUTO_LIVE and MANUAL_LIVE;
//! each surviving allocation retains its original book and action actor.
//!
//! # Provenance travels, it is never re-supplied
//!
//! Each [`StrategyIntent`] carries one [`PositionPin`] — package id, package
//! hash, package version, scenario id, scenario revision, position-policy
//! version, entry decision and management owner (`IMP-40-LIFECYCLE.md` §9/§14).
//! That pin is copied verbatim onto every [`ExecutedAllocation`] it carries,
//! from there onto every
//! [`VirtualFillAllocation`](crate::attribution::VirtualFillAllocation), and
//! from there onto the [`PositionLot`](crate::lot::PositionLot) the fill opens.
//! Nothing downstream takes a pin as an argument, so no seam can pair a broker
//! delta or a filled lot with a strategy state that did not authorize it
//! (`GPT-AUTO-CHECK-8c-0004` P0-1/P0-2).
//!
//! The worked example of §15 is the first golden: `W01 ADD +20` and
//! `W07 EXIT −30` produce one broker order `SELL 10`, an intent attribution of
//! `+20 / −30`, an executed allocation of `W07 → 10`, and an internal netted
//! pair `(W01, W07, 20, fee 0)`.
//!
//! # Determinism (IN-0035)
//!
//! Shared-capital arbitration must not depend on which thread finished first.
//! Order comes from [`OrderingKey`] alone — never from the input slice order,
//! never from a timestamp. Two intents carrying the *same* key are refused
//! ([`NettingError::AmbiguousOrdering`]) rather than ordered arbitrarily, so a
//! shuffled batch either yields a byte-identical result or an error.
//!
//! # Apportionment
//!
//! The broker delta is split across the intents on the delta's side by
//! **largest remainder** (Hamilton) on integer shares:
//!
//! ```text
//! exact_i = delta × qty_i / Σ qty      (Σ over the delta side)
//! base_i  = floor(exact_i)
//! k       = delta − Σ base_i           units still to place
//! ```
//!
//! The `k` leftover units go to the largest fractional remainders; an exact tie
//! is broken by [`OrderingKey`] ascending. `Σ allocated == delta` exactly — a
//! share is never created or dropped by rounding.

use core::cmp::Ordering;

use stock_domain::error::DomainError;
use stock_domain::human::ActionProvenance;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;
use stock_position::{OrderId, Side};
use thiserror::Error;

use crate::lot::LotId;

// ── identifiers ──────────────────────────────────────────────────────────────

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);

        impl TryFrom<String> for $name {
            type Error = NettingError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl $name {
            /// Rejects a blank id — attribution by a blank string is no
            /// attribution at all.
            pub fn new(id: impl Into<String>) -> Result<$name, NettingError> {
                let id = id.into();
                if id.trim().is_empty() {
                    return Err(NettingError::BlankField($field));
                }
                Ok($name(id))
            }

            /// The validated id.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_id!(
    /// Stable id of one strategy intent. The attribution key that survives
    /// netting: both attribution layers and every fill allocation quote it.
    IntentId,
    "intent_id"
);
string_id!(
    /// Strategy that issued an intent. Matches
    /// `PositionPin::management_owner_strategy` for the lot it manages.
    StrategyId,
    "strategy_id"
);

/// Which account a batch belongs to.
///
/// Market is part of the key, not a lookup: KR and US are separate accounts
/// with separate capital, and `IMP-40-LIFECYCLE.md` Acceptance requires
/// "KR/US account cross-reference 0". Two intents that disagree on either axis
/// are refused rather than silently merged.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "AccountKeyWire")]
pub struct AccountKey {
    account_id: String,
    market: MarketId,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountKeyWire {
    account_id: String,
    market: MarketId,
}

impl TryFrom<AccountKeyWire> for AccountKey {
    type Error = NettingError;
    fn try_from(wire: AccountKeyWire) -> Result<Self, Self::Error> {
        Self::new(wire.account_id, wire.market)
    }
}

impl AccountKey {
    /// Rejects a blank account id.
    pub fn new(
        account_id: impl Into<String>,
        market: MarketId,
    ) -> Result<AccountKey, NettingError> {
        let account_id = account_id.into();
        if account_id.trim().is_empty() {
            return Err(NettingError::BlankField("account_key.account_id"));
        }
        Ok(AccountKey { account_id, market })
    }

    /// The validated account id.
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Market this account trades.
    pub const fn market(&self) -> MarketId {
        self.market
    }
}

// ── input ────────────────────────────────────────────────────────────────────

/// One strategy's request, before netting.
///
/// This is the netter's own input shape, deliberately independent of the order
/// record the execution layer builds afterwards: the netter runs *before* an
/// order exists. Transport types (`ipc_domain::*V1`) are never used here
/// (`IMP-CODE-RULES` §1).
///
/// Provenance is the whole [`PositionPin`] rather than a handful of loose
/// strings, so the origin of an intent is one value that travels intact to
/// [`ExecutedAllocation`], [`crate::attribution::VirtualFillAllocation`] and
/// finally [`crate::lot::PositionLot`]. Fields are private and
/// [`StrategyIntent::new`] is the only way in, which is what makes
/// `strategy_id == pin.management_owner_strategy` an invariant rather than a
/// convention (`IMP-CODE-RULES` §2).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "StrategyIntentWire")]
pub struct StrategyIntent {
    provenance: Option<ActionProvenance>,
    intent_id: IntentId,
    strategy_id: StrategyId,
    pin: PositionPin,
    lot_id: Option<LotId>,
    account: AccountKey,
    instrument_id: InstrumentId,
    side: Side,
    qty: Qty,
    limit: Option<Price>,
    ordering: OrderingKey,
    /// The human command's confirmation of a high-value order (`confirm_high_value`,
    /// `STAGE-BOUNDARIES.md` §9-3, [`StrategyIntent::with_high_value_confirmed`]). Absent from
    /// the document when unset, so every intent on file keeps its bytes.
    #[serde(default, skip_serializing_if = "is_false")]
    high_value_confirmed: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StrategyIntentWire {
    provenance: Option<ActionProvenance>,
    intent_id: IntentId,
    strategy_id: StrategyId,
    pin: PositionPin,
    lot_id: Option<LotId>,
    account: AccountKey,
    instrument_id: InstrumentId,
    side: Side,
    qty: Qty,
    limit: Option<Price>,
    ordering: OrderingKey,
    #[serde(default)]
    high_value_confirmed: bool,
}

const fn is_false(value: &bool) -> bool {
    !*value
}

impl TryFrom<StrategyIntentWire> for StrategyIntent {
    type Error = NettingError;
    fn try_from(wire: StrategyIntentWire) -> Result<Self, Self::Error> {
        let mut intent = Self::new(
            wire.intent_id,
            wire.strategy_id,
            wire.pin,
            wire.lot_id,
            wire.account,
            wire.instrument_id,
            wire.side,
            wire.qty,
            wire.limit,
            wire.ordering,
        )?;
        intent.provenance = wire.provenance;
        intent.high_value_confirmed = wire.high_value_confirmed;
        Ok(intent)
    }
}

impl StrategyIntent {
    /// Declares the immutable target book and the independent action actor.
    /// Legacy `new` intents remain explicitly unclassified until this is called.
    pub fn with_provenance(mut self, provenance: ActionProvenance) -> Self {
        self.provenance = Some(provenance);
        self
    }

    /// Attribution of this action; `None` is legacy/unknown, never AUTO by default.
    pub const fn provenance(&self) -> Option<ActionProvenance> {
        self.provenance
    }

    /// The same intent with its human command's confirmation of a high-value order stated
    /// (`confirm_high_value`, `STAGE-BOUNDARIES.md` §9-3): set on a human-origin new-risk `BUY`
    /// whose command carried it, and nowhere else — a `SELL` and an automatic `BUY` are
    /// confirmed by the venue's own rule (`toss_venue::confirm_high_value`).
    pub fn with_high_value_confirmed(mut self) -> Self {
        self.high_value_confirmed = true;
        self
    }

    /// Whether its human command confirmed a high-value order
    /// ([`StrategyIntent::with_high_value_confirmed`]).
    pub const fn high_value_confirmed(&self) -> bool {
        self.high_value_confirmed
    }

    /// The one construction path.
    ///
    /// Refuses a quantity that is not strictly positive whole shares and — the
    /// reason this constructor exists — a pin whose
    /// [`PositionPin::management_owner_strategy`] is not the `strategy_id` that
    /// issued the intent. `STRATEGY.md` §14 gives a lot exactly one management
    /// owner; an intent that says one strategy and pins another would carry
    /// that contradiction all the way to the lot book. That cross-object
    /// equality is the only pin check left here: every *intra*-pin rule (blank
    /// axes, package-hash shape) is enforced by
    /// [`PositionPin::new`](stock_domain::package::PositionPin::new), which is
    /// the pin's only construction path, so a second copy here could only
    /// drift.
    ///
    /// # Errors
    ///
    /// [`NettingError::InvalidQty`] or [`NettingError::OwnerMismatch`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        intent_id: IntentId,
        strategy_id: StrategyId,
        pin: PositionPin,
        lot_id: Option<LotId>,
        account: AccountKey,
        instrument_id: InstrumentId,
        side: Side,
        qty: Qty,
        limit: Option<Price>,
        ordering: OrderingKey,
    ) -> Result<StrategyIntent, NettingError> {
        if qty.scale() != 0 {
            return Err(NettingError::InvalidQty {
                intent_id,
                reason: "must be whole shares (scale 0)",
            });
        }
        if qty.raw() <= 0 {
            return Err(NettingError::InvalidQty {
                intent_id,
                reason: "must be strictly positive",
            });
        }
        if pin.management_owner_strategy() != strategy_id.as_str() {
            return Err(NettingError::OwnerMismatch {
                intent_id,
                strategy_id: strategy_id.as_str().to_string(),
                pin_owner: pin.management_owner_strategy().to_string(),
            });
        }
        Ok(StrategyIntent {
            provenance: None,
            intent_id,
            strategy_id,
            pin,
            lot_id,
            account,
            instrument_id,
            side,
            qty,
            limit,
            ordering,
            high_value_confirmed: false,
        })
    }

    /// Stable intent id, unique inside the batch.
    pub const fn intent_id(&self) -> &IntentId {
        &self.intent_id
    }

    /// Origin management owner, equal to the pin. The action actor is separate.
    pub const fn strategy_id(&self) -> &StrategyId {
        &self.strategy_id
    }

    /// Everything about where the intent came from (`IMP-40` §9 provenance).
    pub const fn pin(&self) -> &PositionPin {
        &self.pin
    }

    /// Lot this intent manages, when it manages an existing one. `None` for an
    /// intent that would open a new lot.
    pub fn lot_id(&self) -> Option<&LotId> {
        self.lot_id.as_ref()
    }

    /// Account the intent is for; must equal the batch account.
    pub const fn account(&self) -> &AccountKey {
        &self.account
    }

    /// Instrument; must equal the batch instrument.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Buy or sell.
    pub const fn side(&self) -> Side {
        self.side
    }

    /// Whole shares, strictly positive.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Limit price; `None` means the execution layer chooses
    /// (`STRATEGY.md` §14 "호가 기반 지정가 집행").
    pub const fn limit(&self) -> Option<Price> {
        self.limit
    }

    /// Causal order. The only ordering input the netter reads.
    pub const fn ordering(&self) -> &OrderingKey {
        &self.ordering
    }
}

/// A cancel request, before duplicate merging.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CancelIntent {
    /// Intent that asked for the cancel.
    pub intent_id: IntentId,
    /// Broker order to cancel.
    pub order_id: OrderId,
    /// Causal order.
    pub ordering: OrderingKey,
}

// ── output ───────────────────────────────────────────────────────────────────

/// The single order the broker is asked for, or nothing when the batch nets flat.
///
/// Fields are private and no constructor is exported: the only `BrokerOrder`
/// that exists is the one [`net_intents`] put inside a [`NettingResult`]. See
/// that type for why (`GPT-AUTO-CHECK-8c-0005` P0-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerOrder {
    account: AccountKey,
    instrument_id: InstrumentId,
    side: Side,
    qty: Qty,
    limit: Option<Price>,
}

impl BrokerOrder {
    /// Account the order belongs to.
    pub const fn account(&self) -> &AccountKey {
        &self.account
    }

    /// Instrument.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Net side.
    pub const fn side(&self) -> Side {
        self.side
    }

    /// Net quantity, strictly positive.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Resolved limit; see [`net_intents`] for the conservative rule.
    pub const fn limit(&self) -> Option<Price> {
        self.limit
    }
}

/// `INTENT_ATTRIBUTION`: what a strategy asked for, at full size.
///
/// Read-only for the same reason as [`NettingResult`]: these rows are a
/// statement about what netting saw, not a shape a caller fills in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntentAttribution {
    provenance: Option<ActionProvenance>,
    intent_id: IntentId,
    strategy_id: StrategyId,
    side: Side,
    qty: Qty,
}

impl IntentAttribution {
    /// Actor and target economic book, even when an intent nets out without a fill.
    pub const fn provenance(&self) -> Option<ActionProvenance> {
        self.provenance
    }

    /// Intent id.
    pub const fn intent_id(&self) -> &IntentId {
        &self.intent_id
    }

    /// Strategy that issued it.
    pub const fn strategy_id(&self) -> &StrategyId {
        &self.strategy_id
    }

    /// Side as requested.
    pub const fn side(&self) -> Side {
        self.side
    }

    /// Quantity as requested — never reduced by netting.
    pub const fn qty(&self) -> Qty {
        self.qty
    }
}

/// `EXECUTED_ALLOCATION`: the share of the broker delta an intent carries.
///
/// Only these rows may receive a fill. The strategy/provenance/lot axes travel
/// with the row so [`crate::attribution`] can build a
/// `VIRTUAL_FILL_ALLOCATION` without a second lookup — lot attribution is
/// preserved through netting (`STRATEGY.md` §14).
///
/// [`ExecutedAllocation::pin`] is the [`StrategyIntent`]'s own pin, copied
/// verbatim. It is also the *only* authority downstream: the bridge reads the
/// submitted order's provenance off one of these rows
/// ([`crate::order::OrderIntent::from_broker_order`]) and the lot book reads a
/// lot's owner off the allocation derived from it, so neither can be handed a
/// pin that names a strategy state which did not authorize the broker delta.
///
/// Which is why the fields are private and no constructor is exported: a row a
/// caller could write is a pin a caller could choose
/// (`GPT-AUTO-CHECK-8c-0005` P0-1).
///
/// ```compile_fail,E0451
/// # use stock_execution::netting::ExecutedAllocation;
/// // No literal: every field is private outside the crate.
/// let forged = ExecutedAllocation {
///     lot_id: None,
///     ..todo!()
/// };
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutedAllocation {
    provenance: Option<ActionProvenance>,
    intent_id: IntentId,
    strategy_id: StrategyId,
    pin: PositionPin,
    lot_id: Option<LotId>,
    side: Side,
    qty: Qty,
    ordering: OrderingKey,
}

impl ExecutedAllocation {
    /// Book and actor copied unchanged from the originating intent.
    pub const fn provenance(&self) -> Option<ActionProvenance> {
        self.provenance
    }

    /// Re-assembles a row that was already produced by [`net_intents`] and
    /// then persisted — the restore half of
    /// [`crate::attribution::FillAllocator`]'s wire shape.
    ///
    /// Crate-private and deliberately unvalidated: the one caller hands the
    /// rows straight to [`crate::attribution::FillAllocator::new`], which
    /// re-applies every rule `net_intents` applied (one side, positive whole
    /// shares, distinct intent, ordering and lot, pin naming the row's own
    /// strategy). Validating here as well would mean two definitions of a
    /// well-formed row; leaving it to the constructor means the restored
    /// allocator is exactly as trustworthy as a freshly built one, and no
    /// caller outside this crate can reach either path
    /// (`GPT-AUTO-CHECK-8c-0005` P0-1).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn restored(
        intent_id: IntentId,
        strategy_id: StrategyId,
        pin: PositionPin,
        lot_id: Option<LotId>,
        side: Side,
        qty: Qty,
        ordering: OrderingKey,
        provenance: Option<ActionProvenance>,
    ) -> ExecutedAllocation {
        ExecutedAllocation {
            provenance,
            intent_id,
            strategy_id,
            pin,
            lot_id,
            side,
            qty,
            ordering,
        }
    }

    /// Intent id.
    pub const fn intent_id(&self) -> &IntentId {
        &self.intent_id
    }

    /// Strategy that issued it.
    pub const fn strategy_id(&self) -> &StrategyId {
        &self.strategy_id
    }

    /// Where the intent came from, copied unchanged from
    /// [`StrategyIntent::pin`].
    pub const fn pin(&self) -> &PositionPin {
        &self.pin
    }

    /// Lot the fill belongs to, when the intent named one.
    pub fn lot_id(&self) -> Option<&LotId> {
        self.lot_id.as_ref()
    }

    /// Side of the broker delta (identical for every row).
    pub const fn side(&self) -> Side {
        self.side
    }

    /// Allocated whole shares; `Σ qty == broker delta qty` exactly.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Causal order, carried so fill apportionment breaks ties the same way.
    pub const fn ordering(&self) -> &OrderingKey {
        &self.ordering
    }
}

/// `INTERNAL_NETTED`: quantity that cancelled inside the account.
///
/// The broker never saw it, so [`InternalNetted::fee`] is zero and no fill
/// allocation exists for it. A strategy's stand-alone counterfactual cost is a
/// research question (`STRATEGY.md` §14), not a ledger entry here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InternalNetted {
    buy_intent_id: IntentId,
    sell_intent_id: IntentId,
    qty: Qty,
    fee: Money,
}

impl InternalNetted {
    /// Buy side of the offset.
    pub const fn buy_intent_id(&self) -> &IntentId {
        &self.buy_intent_id
    }

    /// Sell side of the offset.
    pub const fn sell_intent_id(&self) -> &IntentId {
        &self.sell_intent_id
    }

    /// Offset whole shares.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Always zero: no broker touched this quantity.
    pub const fn fee(&self) -> Money {
        self.fee
    }
}

/// Something the caller must see, which is not a refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NettingWarning {
    /// One strategy is on both sides of the same instrument in one batch.
    ///
    /// The quantity is absorbed like any other offset — self-crossing on the
    /// exchange is worse than netting it internally — but the strategy is named
    /// so the condition is never invisible.
    SelfCross {
        /// Strategy on both sides.
        strategy_id: StrategyId,
    },
    /// Contributing intents disagreed on the limit price.
    ///
    /// The conservative bound was taken (see [`net_intents`]); the full set of
    /// distinct limits is reported so the disagreement is auditable.
    LimitConflict {
        /// The bound actually sent to the broker.
        chosen: Price,
        /// Every distinct limit among the contributors, ascending by raw value.
        distinct: Vec<Price>,
    },
}

/// Everything netting produced for one account × instrument batch.
///
/// # Why this is not a record the caller can fill in
///
/// A [`NettingResult`] is the *evidence* that netting ran: it says which
/// strategy intents authorized this broker delta and under which
/// [`PositionPin`]. [`crate::order::OrderIntent::from_broker_order`] believes
/// it — it reads the submitted order's scenario, package and entry decision
/// straight off one of these rows.
///
/// While every field was public, that check compared two values the same
/// caller had just built: a hand-written `NettingResult` whose `broker_delta`
/// happened to equal the order, carrying a row pinned to any scenario revision
/// at all, passed the bridge without [`net_intents`] ever running
/// (`GPT-AUTO-CHECK-8c-0005` P0-1). So the fields are private, the accessors
/// below are read-only, and [`net_intents`] is the only function in the crate
/// that constructs one:
///
/// ```compile_fail,E0451
/// # use stock_execution::netting::NettingResult;
/// // No literal: every field is private outside the crate.
/// let forged = NettingResult {
///     broker_delta: None,
///     ..todo!()
/// };
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NettingResult {
    account: AccountKey,
    instrument_id: InstrumentId,
    broker_delta: Option<BrokerOrder>,
    intent_attribution: Vec<IntentAttribution>,
    executed_allocation: Vec<ExecutedAllocation>,
    internal_netted: Vec<InternalNetted>,
    warnings: Vec<NettingWarning>,
}

impl NettingResult {
    /// Account the batch belongs to.
    pub const fn account(&self) -> &AccountKey {
        &self.account
    }

    /// Instrument the batch belongs to.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// The one broker order, or `None` when buys and sells cancel exactly.
    pub const fn broker_delta(&self) -> Option<&BrokerOrder> {
        self.broker_delta.as_ref()
    }

    /// Layer 1: original intents, ordered by [`OrderingKey`].
    pub fn intent_attribution(&self) -> &[IntentAttribution] {
        &self.intent_attribution
    }

    /// Layer 2: shares of the broker delta, ordered by [`OrderingKey`].
    pub fn executed_allocation(&self) -> &[ExecutedAllocation] {
        &self.executed_allocation
    }

    /// Internally cancelled quantity, fee zero.
    pub fn internal_netted(&self) -> &[InternalNetted] {
        &self.internal_netted
    }

    /// Conditions the caller must see.
    pub fn warnings(&self) -> &[NettingWarning] {
        &self.warnings
    }

    /// Quantity the broker is asked for, zero when the batch nets flat.
    pub fn broker_qty_raw(&self) -> i64 {
        self.broker_delta.as_ref().map_or(0, |o| o.qty.raw())
    }

    /// `Σ EXECUTED_ALLOCATION` in whole shares.
    pub fn executed_qty_raw(&self) -> i64 {
        self.executed_allocation.iter().map(|a| a.qty.raw()).sum()
    }

    /// `Σ INTERNAL_NETTED` in whole shares.
    pub fn internal_netted_qty_raw(&self) -> i64 {
        self.internal_netted.iter().map(|n| n.qty.raw()).sum()
    }

    /// The intent id the broker delta is submitted under, when there is a delta.
    ///
    /// A netted order is carried by one or more [`ExecutedAllocation`] rows and
    /// exactly one of them names the submission ([`crate::idempotency`] keys a
    /// submit on `intent_id` + `intent_revision`). Which one is a *choice*, and
    /// a choice that changes across a restart would change the idempotency
    /// digest of the very same delta — so it is made here, by the same rule the
    /// rest of this module orders by: the causally first contributor
    /// ([`OrderingKey`] ascending, and `net_intents` has already refused a
    /// batch whose keys tie).
    ///
    /// Any other contributing row is a legitimate carrier too; the bridge
    /// accepts whichever contributor the caller names and refuses everything
    /// else. This is the answer for a caller that has no reason to prefer one.
    pub fn submit_identity(&self) -> Option<&IntentId> {
        self.executed_allocation
            .iter()
            .min_by(|a, b| a.ordering.cmp(&b.ordering))
            .map(|row| &row.intent_id)
    }
}

// ── errors ───────────────────────────────────────────────────────────────────

/// Every way netting refuses a batch. A refusal leaves the caller holding the
/// unchanged input; nothing is partially netted.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NettingError {
    /// A required identifier was blank.
    #[error("{0} must not be blank")]
    BlankField(&'static str),

    /// The batch carried no intents. Netting nothing is a caller bug, not an
    /// empty result.
    #[error("netting batch is empty")]
    NoIntents,

    /// An intent belongs to a different account — a different account id, or
    /// the other market. KR/US never share a batch.
    #[error(
        "intent {intent_id} belongs to account {found} ({found_market}), not {expected} ({expected_market})"
    )]
    AccountMismatch {
        /// Offending intent.
        intent_id: IntentId,
        /// Account id on the intent.
        found: String,
        /// Market on the intent.
        found_market: MarketId,
        /// Batch account id.
        expected: String,
        /// Batch market.
        expected_market: MarketId,
    },

    /// An intent is for a different instrument.
    #[error("intent {intent_id} is for instrument {found}, not {expected}")]
    InstrumentMismatch {
        /// Offending intent.
        intent_id: IntentId,
        /// Instrument on the intent.
        found: String,
        /// Batch instrument.
        expected: String,
    },

    /// Two intents share an id, so attribution would be ambiguous.
    #[error("duplicate intent id {0}")]
    DuplicateIntent(IntentId),

    /// Two intents **on the same side** name the same lot. Both would become
    /// [`ExecutedAllocation`] rows of one broker order, so one broker fill
    /// would produce two [`VirtualFillAllocation`](crate::attribution::VirtualFillAllocation)
    /// rows for one lot — and because lot identity is the broker `fill_id`
    /// plus its facts ([`crate::fill`], IN-0053), an equal split (5/5 of a
    /// fill of 10) makes the two rows *identical*: the lot book applies the
    /// first and reports the second as a replay. The broker moved 10 shares
    /// and the lot moved 5, with nothing raised
    /// (`GPT-AUTO-CHECK-8c-0006` P0-1).
    ///
    /// `STRATEGY.md`:150 gives a lot one `management_owner_strategy` and says
    /// two PMs mutating one lot is structurally impossible; the Position
    /// Coordinator that guarantees it sits **before** this netter in the
    /// frozen pipeline (`STRATEGY.md` §14). This refusal makes that promise
    /// fail-closed here too, before a broker order exists.
    #[error(
        "intents {} name lot {lot_id} on the same side; one lot has one manager",
        .intents.iter().map(IntentId::as_str).collect::<Vec<_>>().join(", ")
    )]
    DuplicateLot {
        /// Lot both intents name.
        lot_id: LotId,
        /// The two offending intents, first seen first, in
        /// [`OrderingKey`] order.
        intents: Vec<IntentId>,
    },

    /// Two intents share an [`OrderingKey`]. Ordering them arbitrarily would
    /// make the result depend on thread completion order (IN-0035), so the
    /// batch is refused instead.
    #[error("two intents share ordering key {0}; order would not be deterministic")]
    AmbiguousOrdering(String),

    /// A quantity was zero, negative, or not whole shares.
    #[error("intent {intent_id} quantity is invalid: {reason}")]
    InvalidQty {
        /// Offending intent.
        intent_id: IntentId,
        /// What was wrong.
        reason: &'static str,
    },

    /// The intent's `strategy_id` and its pin's
    /// [`PositionPin::management_owner_strategy`] name different strategies.
    /// `STRATEGY.md` §14 gives a lot one management owner, so the two cannot
    /// disagree at the point the provenance enters the chain.
    #[error("intent {intent_id} is issued by {strategy_id} but pinned to owner {pin_owner}")]
    OwnerMismatch {
        /// Offending intent.
        intent_id: IntentId,
        /// Strategy on the intent.
        strategy_id: String,
        /// Owner named by the pin.
        pin_owner: String,
    },

    /// Two values that must live on one grid had different scales.
    #[error("scale mismatch in {0}")]
    ScaleMismatch(&'static str),

    /// Integer arithmetic would have overflowed.
    #[error("numeric overflow in {0}")]
    Overflow(&'static str),

    /// A `stock-domain` constructor refused a value.
    #[error("domain: {0}")]
    Domain(#[from] DomainError),
}

impl NettingError {
    fn from_apportion(field: &'static str, fault: ApportionFault) -> NettingError {
        match fault {
            ApportionFault::NoWeights => NettingError::NoIntents,
            ApportionFault::Overflow => NettingError::Overflow(field),
        }
    }
}

// ── apportionment (shared with `crate::attribution`) ─────────────────────────

/// Why an apportionment could not be computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApportionFault {
    /// No weights, or every weight zero: there is nothing to divide by.
    NoWeights,
    /// `total × weight` exceeded the integer range.
    Overflow,
}

/// Largest-remainder apportionment of `total` across `weights`.
///
/// `keys[i]` breaks an exact tie between equal remainders, ascending, so the
/// answer depends only on the causal order and not on the input slice order.
/// The postcondition `Σ result == total` holds exactly; no unit is invented or
/// dropped. `total` and every weight must be non-negative.
pub(crate) fn apportion(
    total: i64,
    weights: &[i64],
    keys: &[&OrderingKey],
) -> Result<Vec<i64>, ApportionFault> {
    if weights.is_empty() || weights.len() != keys.len() {
        return Err(ApportionFault::NoWeights);
    }
    if total < 0 || weights.iter().any(|w| *w < 0) {
        return Err(ApportionFault::Overflow);
    }
    let sum: i128 = weights.iter().map(|w| i128::from(*w)).sum();
    if sum <= 0 {
        return Err(ApportionFault::NoWeights);
    }

    let total_i = i128::from(total);
    let mut base = Vec::with_capacity(weights.len());
    let mut remainder = Vec::with_capacity(weights.len());
    for weight in weights {
        let numerator = total_i
            .checked_mul(i128::from(*weight))
            .ok_or(ApportionFault::Overflow)?;
        let quotient = numerator / sum;
        base.push(quotient);
        remainder.push(numerator - quotient * sum);
    }

    let placed: i128 = base.iter().sum();
    let mut leftover = total_i - placed;

    let mut order: Vec<usize> = (0..weights.len()).collect();
    order.sort_by(|a, b| match remainder[*b].cmp(&remainder[*a]) {
        Ordering::Equal => keys[*a].cmp(keys[*b]),
        other => other,
    });
    for index in order {
        if leftover == 0 {
            break;
        }
        base[index] += 1;
        leftover -= 1;
    }

    base.into_iter()
        .map(|value| i64::try_from(value).map_err(|_| ApportionFault::Overflow))
        .collect()
}

// ── netting ──────────────────────────────────────────────────────────────────

/// Nets one account × instrument batch into at most one broker order.
///
/// # Scope
///
/// Every intent must name `account` and `instrument`; a foreign account, the
/// other market or another instrument is [`NettingError::AccountMismatch`] /
/// [`NettingError::InstrumentMismatch`], never a silent merge. This is where
/// "KR/US account cross-reference 0" (`IMP-40-LIFECYCLE.md` Acceptance) is
/// enforced.
///
/// Two intents on the **same side** naming the same lot are
/// [`NettingError::DuplicateLot`], refused before any broker order is built:
/// a lot has one manager (`STRATEGY.md`:150) and two contributors to one
/// broker fill cannot both be applied to it. Opposite sides on one lot are the
/// self-cross of §15 and stay legal — only the delta side is ever allocated.
///
/// # Limit resolution
///
/// The delta carries one limit, but the contributing intents may each have
/// their own. Only intents with a **non-zero executed allocation** constrain it
/// — an intent whose whole size was netted internally never reaches the broker.
/// Among those, `None` (market) adds no constraint, and the surviving limits
/// are reduced to the bound that violates nobody:
///
/// * `BUY`  → the **minimum** limit (never pay more than someone agreed to),
/// * `SELL` → the **maximum** limit (never receive less than someone agreed to).
///
/// When the contributors disagree, the chosen bound may leave the order
/// unmarketable. That is the conservative failure: an unfilled order is
/// recoverable, a fill outside a strategy's stated limit is not. The
/// disagreement is reported as [`NettingWarning::LimitConflict`] rather than
/// resolved quietly.
pub fn net_intents(
    account: &AccountKey,
    instrument: &InstrumentId,
    intents: &[StrategyIntent],
) -> Result<NettingResult, NettingError> {
    if intents.is_empty() {
        return Err(NettingError::NoIntents);
    }

    // Scope: the per-intent invariants (quantity, provenance, owner) are
    // already guaranteed by `StrategyIntent::new`, so only what the *batch*
    // decides is checked here. Validated before anything is computed, so a
    // refusal never leaves a half-built result.
    for intent in intents {
        if intent.account != *account {
            return Err(NettingError::AccountMismatch {
                intent_id: intent.intent_id.clone(),
                found: intent.account.account_id().to_string(),
                found_market: intent.account.market(),
                expected: account.account_id().to_string(),
                expected_market: account.market(),
            });
        }
        if intent.instrument_id != *instrument {
            return Err(NettingError::InstrumentMismatch {
                intent_id: intent.intent_id.clone(),
                found: intent.instrument_id.as_str().to_string(),
                expected: instrument.as_str().to_string(),
            });
        }
    }

    let mut sorted: Vec<&StrategyIntent> = intents.iter().collect();
    sorted.sort_by(|a, b| a.ordering.cmp(&b.ordering));
    for pair in sorted.windows(2) {
        if pair[0].ordering == pair[1].ordering {
            return Err(NettingError::AmbiguousOrdering(
                pair[0].ordering.stable_id.clone(),
            ));
        }
    }
    for (position, intent) in sorted.iter().enumerate() {
        if sorted[..position]
            .iter()
            .any(|seen| seen.intent_id == intent.intent_id)
        {
            return Err(NettingError::DuplicateIntent(intent.intent_id.clone()));
        }
        // One lot, one manager (`STRATEGY.md`:150) — enforced on the side
        // axis, because that is where two contributors can reach one broker
        // fill. Two same-side intents on one lot both land in
        // `executed_allocation`, and an equal split makes their fill
        // allocations indistinguishable, so the lot book replays the second
        // instead of applying it (`GPT-AUTO-CHECK-8c-0006` P0-1). Opposite
        // sides cannot: only the delta side is allocated, so the other side's
        // row never exists — that is the self-cross of §15, which stays legal
        // and internally netted.
        if let Some(lot) = intent.lot_id.as_ref()
            && let Some(seen) = sorted[..position]
                .iter()
                .find(|seen| seen.side == intent.side && seen.lot_id.as_ref() == Some(lot))
        {
            return Err(NettingError::DuplicateLot {
                lot_id: lot.clone(),
                intents: vec![seen.intent_id.clone(), intent.intent_id.clone()],
            });
        }
    }

    // One price grid per batch: mixing scales would make `min`/`max` on raws
    // meaningless.
    let mut limit_scale: Option<u8> = None;
    for intent in &sorted {
        if let Some(limit) = intent.limit {
            match limit_scale {
                None => limit_scale = Some(limit.scale()),
                Some(scale) if scale != limit.scale() => {
                    return Err(NettingError::ScaleMismatch("strategy_intent.limit"));
                }
                Some(_) => {}
            }
        }
    }

    let intent_attribution: Vec<IntentAttribution> = sorted
        .iter()
        .map(|intent| IntentAttribution {
            provenance: intent.provenance,
            intent_id: intent.intent_id.clone(),
            strategy_id: intent.strategy_id.clone(),
            side: intent.side,
            qty: intent.qty,
        })
        .collect();

    let total_buy = sum_side(&sorted, Side::Buy)?;
    let total_sell = sum_side(&sorted, Side::Sell)?;

    let delta_side = match total_buy.cmp(&total_sell) {
        Ordering::Greater => Some(Side::Buy),
        Ordering::Less => Some(Side::Sell),
        Ordering::Equal => None,
    };
    let delta_raw = (total_buy - total_sell).abs();

    // Executed allocation: the delta side splits the delta; the other side
    // reaches the broker with nothing.
    let mut executed_allocation: Vec<ExecutedAllocation> = Vec::new();
    let mut executed_raw: Vec<(IntentId, i64)> = Vec::new();
    if let Some(side) = delta_side {
        let side_intents: Vec<&StrategyIntent> = sorted
            .iter()
            .copied()
            .filter(|intent| intent.side == side)
            .collect();
        let weights: Vec<i64> = side_intents.iter().map(|intent| intent.qty.raw()).collect();
        let keys: Vec<&OrderingKey> = side_intents.iter().map(|intent| &intent.ordering).collect();
        let shares = apportion(delta_raw, &weights, &keys)
            .map_err(|fault| NettingError::from_apportion("netting.executed_allocation", fault))?;

        for (intent, share) in side_intents.iter().zip(shares.iter()) {
            executed_raw.push((intent.intent_id.clone(), *share));
            if *share == 0 {
                continue;
            }
            executed_allocation.push(ExecutedAllocation {
                provenance: intent.provenance,
                intent_id: intent.intent_id.clone(),
                strategy_id: intent.strategy_id.clone(),
                pin: intent.pin.clone(),
                lot_id: intent.lot_id.clone(),
                side,
                qty: Qty::new(*share, 0)?,
                ordering: intent.ordering.clone(),
            });
        }
    }

    // Internal netting: whatever the broker delta does not carry.
    let zero_fee = Money::new(0, 0)?;
    let mut buy_remaining: Vec<(&StrategyIntent, i64)> = Vec::new();
    let mut sell_remaining: Vec<(&StrategyIntent, i64)> = Vec::new();
    for intent in &sorted {
        let executed = executed_raw
            .iter()
            .find(|(id, _)| *id == intent.intent_id)
            .map_or(0, |(_, share)| *share);
        let netted = intent.qty.raw() - executed;
        if netted <= 0 {
            continue;
        }
        match intent.side {
            Side::Buy => buy_remaining.push((intent, netted)),
            Side::Sell => sell_remaining.push((intent, netted)),
        }
    }

    let mut internal_netted: Vec<InternalNetted> = Vec::new();
    let mut buy_index = 0usize;
    let mut sell_index = 0usize;
    while buy_index < buy_remaining.len() && sell_index < sell_remaining.len() {
        let take = buy_remaining[buy_index].1.min(sell_remaining[sell_index].1);
        if take > 0 {
            internal_netted.push(InternalNetted {
                buy_intent_id: buy_remaining[buy_index].0.intent_id.clone(),
                sell_intent_id: sell_remaining[sell_index].0.intent_id.clone(),
                qty: Qty::new(take, 0)?,
                fee: zero_fee,
            });
            buy_remaining[buy_index].1 -= take;
            sell_remaining[sell_index].1 -= take;
        }
        if buy_remaining[buy_index].1 == 0 {
            buy_index += 1;
        }
        if sell_index < sell_remaining.len() && sell_remaining[sell_index].1 == 0 {
            sell_index += 1;
        }
    }

    // Warnings.
    let mut warnings: Vec<NettingWarning> = Vec::new();
    let mut self_crossing: Vec<&StrategyId> = Vec::new();
    for intent in &sorted {
        let crosses = sorted
            .iter()
            .any(|other| other.strategy_id == intent.strategy_id && other.side != intent.side);
        if crosses && !self_crossing.contains(&&intent.strategy_id) {
            self_crossing.push(&intent.strategy_id);
        }
    }
    self_crossing.sort();
    for strategy_id in self_crossing {
        warnings.push(NettingWarning::SelfCross {
            strategy_id: strategy_id.clone(),
        });
    }

    // Broker delta, with the conservative limit.
    let broker_delta = match delta_side {
        None => None,
        Some(side) => {
            let contributing: Vec<Price> = executed_allocation
                .iter()
                .filter_map(|allocation| {
                    sorted
                        .iter()
                        .find(|intent| intent.intent_id == allocation.intent_id)
                        .and_then(|intent| intent.limit)
                })
                .collect();
            let limit = resolve_limit(side, &contributing, &mut warnings)?;
            Some(BrokerOrder {
                account: account.clone(),
                instrument_id: instrument.clone(),
                side,
                qty: Qty::new(delta_raw, 0)?,
                limit,
            })
        }
    };

    Ok(NettingResult {
        account: account.clone(),
        instrument_id: instrument.clone(),
        broker_delta,
        intent_attribution,
        executed_allocation,
        internal_netted,
        warnings,
    })
}

/// `Σ qty` of one side, in whole shares.
fn sum_side(intents: &[&StrategyIntent], side: Side) -> Result<i64, NettingError> {
    let mut total: i64 = 0;
    for intent in intents.iter().filter(|intent| intent.side == side) {
        total = total
            .checked_add(intent.qty.raw())
            .ok_or(NettingError::Overflow("netting.side_total"))?;
    }
    Ok(total)
}

/// The bound that violates none of `limits`, pushing a `LimitConflict` warning
/// when they disagree. An empty set means market.
fn resolve_limit(
    side: Side,
    limits: &[Price],
    warnings: &mut Vec<NettingWarning>,
) -> Result<Option<Price>, NettingError> {
    let Some(first) = limits.first().copied() else {
        return Ok(None);
    };
    let mut chosen = first;
    for limit in limits {
        if limit.scale() != chosen.scale() {
            return Err(NettingError::ScaleMismatch("netting.limit"));
        }
        let take = match side {
            Side::Buy => limit.raw() < chosen.raw(),
            Side::Sell => limit.raw() > chosen.raw(),
        };
        if take {
            chosen = *limit;
        }
    }

    let mut distinct: Vec<Price> = Vec::new();
    for limit in limits {
        if !distinct.contains(limit) {
            distinct.push(*limit);
        }
    }
    if distinct.len() > 1 {
        distinct.sort_by_key(|price| price.raw());
        warnings.push(NettingWarning::LimitConflict { chosen, distinct });
    }
    Ok(Some(chosen))
}

/// Merges duplicate cancel requests: one row per broker order id
/// (`STRATEGY.md` §14 "중복 cancel/replace 병합").
///
/// The surviving row is the causally **first** request for that order id, and
/// the output is ordered by [`OrderingKey`]. Two cancels sharing an ordering key
/// are refused for the same reason [`net_intents`] refuses them.
pub fn dedup_cancels(cancels: &[CancelIntent]) -> Result<Vec<CancelIntent>, NettingError> {
    let mut sorted: Vec<&CancelIntent> = cancels.iter().collect();
    sorted.sort_by(|a, b| a.ordering.cmp(&b.ordering));
    for pair in sorted.windows(2) {
        if pair[0].ordering == pair[1].ordering {
            return Err(NettingError::AmbiguousOrdering(
                pair[0].ordering.stable_id.clone(),
            ));
        }
    }

    let mut merged: Vec<CancelIntent> = Vec::new();
    for cancel in sorted {
        if merged.iter().any(|kept| kept.order_id == cancel.order_id) {
            continue;
        }
        merged.push(cancel.clone());
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    //! The one check that only a crate-internal test can reach.
    //!
    //! [`crate::attribution::FillAllocator::new`] refuses an
    //! [`ExecutedAllocation`] whose pin names a different strategy than the row
    //! credits. Since `GPT-AUTO-CHECK-8c-0005` P0-1 the row's fields are
    //! private and [`net_intents`] — which inherits the invariant from
    //! [`StrategyIntent::new`] — is its only producer, so no external caller can
    //! build that contradiction any more. The guard stays as the check that
    //! would catch this module drifting, and this is where it is exercised.

    use stock_domain::instrument::InstrumentId;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Qty;
    use stock_domain::package::PositionPin;
    use stock_domain::time::OrderingKey;
    use stock_position::{OrderId, Side};

    use super::{AccountKey, ExecutedAllocation, IntentId, StrategyId};
    use crate::attribution::{AttributionError, FillAllocator};
    use crate::lot::LotId;

    #[test]
    fn an_allocation_pinned_to_another_strategy_is_refused() {
        let row = ExecutedAllocation {
            provenance: None,
            intent_id: IntentId::new("i-w07").expect("intent id"),
            strategy_id: StrategyId::new("W07").expect("strategy id"),
            pin: PositionPin::new(
                "pkg-W01".to_string(),
                "b".repeat(64),
                "1.0.0".to_string(),
                "scn-W01".to_string(),
                3,
                "pm.v1".to_string(),
                "dec-W01".to_string(),
                "W01".to_string(),
            )
            .expect("pin"),
            lot_id: Some(LotId::new("lot-W07").expect("lot id")),
            side: Side::Buy,
            qty: Qty::new(30, 0).expect("qty"),
            ordering: OrderingKey {
                engine_delivery_seq: 2,
                priority_class: 0,
                source_seq: 2,
                stable_id: "evt-0002".to_string(),
            },
        };

        let err = FillAllocator::new(&[row], OrderId::new("brk-1").expect("order id"))
            .expect_err("the row credits W07 and pins W01");
        assert_eq!(
            err,
            AttributionError::InvalidField {
                field: "allocation.pin.management_owner_strategy",
                reason: "must name the allocation's own strategy",
            }
        );
    }

    #[test]
    fn the_batch_that_produces_such_a_row_cannot_be_netted() {
        // The same contradiction one layer up: `StrategyIntent::new` refuses
        // it, so `net_intents` has no batch that could emit the row above.
        let account = AccountKey::new("KR-ACCT-1", MarketId::Kr).expect("account");
        let err = super::StrategyIntent::new(
            IntentId::new("i-w07").expect("intent id"),
            StrategyId::new("W07").expect("strategy id"),
            PositionPin::new(
                "pkg-W01".to_string(),
                "b".repeat(64),
                "1.0.0".to_string(),
                "scn-W01".to_string(),
                3,
                "pm.v1".to_string(),
                "dec-W01".to_string(),
                "W01".to_string(),
            )
            .expect("pin"),
            Some(LotId::new("lot-W07").expect("lot id")),
            account,
            InstrumentId::new("KR:005930").expect("instrument"),
            Side::Buy,
            Qty::new(30, 0).expect("qty"),
            None,
            OrderingKey {
                engine_delivery_seq: 2,
                priority_class: 0,
                source_seq: 2,
                stable_id: "evt-0002".to_string(),
            },
        )
        .expect_err("owner mismatch");
        assert!(matches!(err, super::NettingError::OwnerMismatch { .. }));
    }
}
