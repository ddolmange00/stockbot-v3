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
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::time::OrderingKey;
use stock_position::{OrderId, Side};
use thiserror::Error;

use crate::lot::LotId;

// ── identifiers ──────────────────────────────────────────────────────────────

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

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
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct AccountKey {
    account_id: String,
    market: MarketId,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrategyIntent {
    /// Stable intent id, unique inside the batch.
    pub intent_id: IntentId,
    /// Strategy that issued it.
    pub strategy_id: StrategyId,
    /// Scenario that produced it.
    pub scenario_id: String,
    /// Immutable scenario revision.
    pub scenario_revision: u32,
    /// Content address of the strategy package that produced it.
    pub package_hash: String,
    /// Lot this intent manages, when it manages an existing one. `None` for an
    /// intent that would open a new lot.
    pub lot_id: Option<LotId>,
    /// Account the intent is for; must equal the batch account.
    pub account: AccountKey,
    /// Instrument; must equal the batch instrument.
    pub instrument_id: InstrumentId,
    /// Buy or sell.
    pub side: Side,
    /// Whole shares, strictly positive.
    pub qty: Qty,
    /// Limit price; `None` means the execution layer chooses
    /// (`STRATEGY.md` §14 "호가 기반 지정가 집행").
    pub limit: Option<Price>,
    /// Causal order. The only ordering input the netter reads.
    pub ordering: OrderingKey,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerOrder {
    /// Account the order belongs to.
    pub account: AccountKey,
    /// Instrument.
    pub instrument_id: InstrumentId,
    /// Net side.
    pub side: Side,
    /// Net quantity, strictly positive.
    pub qty: Qty,
    /// Resolved limit; see [`net_intents`] for the conservative rule.
    pub limit: Option<Price>,
}

/// `INTENT_ATTRIBUTION`: what a strategy asked for, at full size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntentAttribution {
    /// Intent id.
    pub intent_id: IntentId,
    /// Strategy that issued it.
    pub strategy_id: StrategyId,
    /// Side as requested.
    pub side: Side,
    /// Quantity as requested — never reduced by netting.
    pub qty: Qty,
}

/// `EXECUTED_ALLOCATION`: the share of the broker delta an intent carries.
///
/// Only these rows may receive a fill. The strategy/scenario/lot axes travel
/// with the row so [`crate::attribution`] can build a
/// `VIRTUAL_FILL_ALLOCATION` without a second lookup — lot attribution is
/// preserved through netting (`STRATEGY.md` §14).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutedAllocation {
    /// Intent id.
    pub intent_id: IntentId,
    /// Strategy that issued it.
    pub strategy_id: StrategyId,
    /// Scenario that produced it.
    pub scenario_id: String,
    /// Immutable scenario revision.
    pub scenario_revision: u32,
    /// Lot the fill belongs to, when the intent named one.
    pub lot_id: Option<LotId>,
    /// Side of the broker delta (identical for every row).
    pub side: Side,
    /// Allocated whole shares; `Σ qty == broker delta qty` exactly.
    pub qty: Qty,
    /// Causal order, carried so fill apportionment breaks ties the same way.
    pub ordering: OrderingKey,
}

/// `INTERNAL_NETTED`: quantity that cancelled inside the account.
///
/// The broker never saw it, so [`InternalNetted::fee`] is zero and no fill
/// allocation exists for it. A strategy's stand-alone counterfactual cost is a
/// research question (`STRATEGY.md` §14), not a ledger entry here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InternalNetted {
    /// Buy side of the offset.
    pub buy_intent_id: IntentId,
    /// Sell side of the offset.
    pub sell_intent_id: IntentId,
    /// Offset whole shares.
    pub qty: Qty,
    /// Always zero: no broker touched this quantity.
    pub fee: Money,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NettingResult {
    /// Account the batch belongs to.
    pub account: AccountKey,
    /// Instrument the batch belongs to.
    pub instrument_id: InstrumentId,
    /// The one broker order, or `None` when buys and sells cancel exactly.
    pub broker_delta: Option<BrokerOrder>,
    /// Layer 1: original intents, ordered by [`OrderingKey`].
    pub intent_attribution: Vec<IntentAttribution>,
    /// Layer 2: shares of the broker delta, ordered by [`OrderingKey`].
    pub executed_allocation: Vec<ExecutedAllocation>,
    /// Internally cancelled quantity, fee zero.
    pub internal_netted: Vec<InternalNetted>,
    /// Conditions the caller must see.
    pub warnings: Vec<NettingWarning>,
}

impl NettingResult {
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

    // Validate every intent before anything is computed, so a refusal never
    // leaves a half-built result.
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
        if intent.qty.scale() != 0 {
            return Err(NettingError::InvalidQty {
                intent_id: intent.intent_id.clone(),
                reason: "must be whole shares (scale 0)",
            });
        }
        if intent.qty.raw() <= 0 {
            return Err(NettingError::InvalidQty {
                intent_id: intent.intent_id.clone(),
                reason: "must be strictly positive",
            });
        }
        if intent.scenario_id.trim().is_empty() {
            return Err(NettingError::BlankField("strategy_intent.scenario_id"));
        }
        if intent.package_hash.trim().is_empty() {
            return Err(NettingError::BlankField("strategy_intent.package_hash"));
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
                intent_id: intent.intent_id.clone(),
                strategy_id: intent.strategy_id.clone(),
                scenario_id: intent.scenario_id.clone(),
                scenario_revision: intent.scenario_revision,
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
