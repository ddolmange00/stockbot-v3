//! Fill attribution ledger — one broker fill, many strategy shares.
//!
//! Source: `STRATEGY.md` §14 "Fill Attribution Ledger \[목표\]". The broker's
//! `BROKER_FILL` is the account × instrument truth; strategy attribution is a
//! *separate* book of `VIRTUAL_FILL_ALLOCATION` rows, and L2 (strategy)
//! performance parts from L3 (portfolio) performance exactly here.
//!
//! # What may be attributed
//!
//! Only the `EXECUTED_ALLOCATION` rows from [`crate::netting`]. The
//! `INTERNAL_NETTED` quantity never reached a broker, so it can never produce a
//! row here: inventing one would fabricate turnover and fees that did not
//! happen (`STRATEGY.md` §14). The rule is structural rather than checked —
//! [`FillAllocator`] is built from executed allocations, and an internally
//! netted share is simply not in it.
//!
//! # Conservation
//!
//! For every fill:
//!
//! ```text
//! Σ allocated_qty == fill.qty
//! Σ allocated_fee == fill.fee
//! ```
//!
//! exactly, in integer minor units. Quantity is apportioned pro rata across the
//! intents' *remaining* allocation by largest remainder, fees pro rata across
//! the quantity just allocated by the same rule, ties broken by
//! [`stock_domain::time::OrderingKey`] ascending
//! (`crate::netting::apportion`). No rounding residue is left behind and none
//! is invented.
//!
//! # Partial fills, duplicates and contradictions
//!
//! [`FillAllocator`] carries `remaining_by_intent` across fills, so a broker
//! order that arrives as several fills is allocated in order without the caller
//! tracking anything. A fill id that has already been applied **and still says
//! the same thing** returns its stored rows and changes no state
//! (`IMP-CODE-RULES` §7: an already successful key returns the existing
//! result). The same id saying something else is
//! [`AttributionError::FillConflict`], not a success: this ledger and
//! [`crate::order::OrderRecord`] share one definition of fill identity
//! ([`crate::fill`], IN-0053), so neither can launder a contradiction the other
//! would catch. A fill beyond the outstanding allocation is
//! [`AttributionError::OverFill`] — never a silent extra share.
//!
//! # Slippage
//!
//! `allocated_slippage = (fill.price − reference) × allocated_qty`, signed so
//! that **positive is cost**: a buy above the reference and a sell below it
//! both come out positive. Without a reference price the field is `None`; it is
//! never downgraded to zero, because "we do not know the slippage" and "there
//! was no slippage" are different facts (`.claude/rules/principles.md` D).

use std::collections::BTreeMap;

use stock_domain::error::DomainError;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;
use stock_position::{FillId, OrderId, Side};
use thiserror::Error;

use crate::fill::{FillFacts, FillFactsError, FillLedger, FillVerdict};
use crate::lot::LotId;
use crate::netting::{ExecutedAllocation, IntentId, StrategyId, apportion};

/// The broker's own truth about one execution: account × instrument net, with
/// no strategy in it.
///
/// [`BrokerFill::from_fill_event`](crate::attribution::BrokerFill::from_fill_event) is the one path from an
/// [`crate::order::OrderEvent::Fill`] to this type: it copies `fill_id`, `qty`,
/// `price` and `fee` unchanged and adds the order's side. That is what makes
/// the [`FillFacts`] this ledger compares field-for-field the ones the order
/// ledger compared, so the two cannot reach different verdicts on the same
/// broker message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerFill {
    /// Broker fill id — the idempotency key for this ledger.
    pub fill_id: FillId,
    /// Broker order this fill belongs to.
    pub order_id: OrderId,
    /// Side as executed.
    pub side: Side,
    /// Whole shares executed, strictly positive.
    pub qty: Qty,
    /// Execution price.
    pub price: Price,
    /// Broker fee for this fill, on the price grid, never negative.
    pub fee: Money,
}

/// How a fill is divided across the intents that carried the order.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AllocationRule {
    /// Pro rata over each intent's remaining executed allocation, largest
    /// remainder, [`OrderingKey`] tie-break.
    ProRata,
}

impl AllocationRule {
    /// Stable version string stamped on every row, so a re-read of the ledger
    /// knows which rule produced it (`STRATEGY.md` §14
    /// `allocation_rule_version`).
    pub const fn version(self) -> &'static str {
        match self {
            AllocationRule::ProRata => "pro_rata.v1",
        }
    }
}

/// One `VIRTUAL_FILL_ALLOCATION` row (`STRATEGY.md` §14).
///
/// Fields are private and there is no constructor: a row exists only because
/// [`FillAllocator::allocate`] (or its one-shot wrapper [`allocate_fill`])
/// divided a real [`BrokerFill`] across a real
/// [`ExecutedAllocation`]. It is the value [`crate::lot::LotLedger`] pins a lot
/// to and the one it dedups on, so a hand-written row would be a pin and a
/// fill identity of the caller's choosing (`GPT-AUTO-CHECK-8c-0005` P0-1):
///
/// ```compile_fail,E0451
/// # use stock_execution::attribution::VirtualFillAllocation;
/// // No literal: every field is private outside the crate.
/// let forged = VirtualFillAllocation {
///     allocation_rule_version: "pro_rata.v1",
///     ..todo!()
/// };
/// ```
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct VirtualFillAllocation {
    fill_id: FillId,
    intent_id: IntentId,
    strategy_id: StrategyId,
    pin: PositionPin,
    lot_id: Option<LotId>,
    allocated_qty: Qty,
    allocated_fee: Money,
    allocated_slippage: Option<Money>,
    allocation_rule_version: &'static str,
}

impl VirtualFillAllocation {
    /// Broker fill this row came from.
    pub const fn fill_id(&self) -> &FillId {
        &self.fill_id
    }

    /// Intent that carried the share; the join key back to
    /// `INTENT_ATTRIBUTION`.
    pub const fn intent_id(&self) -> &IntentId {
        &self.intent_id
    }

    /// Strategy credited.
    pub const fn strategy_id(&self) -> &StrategyId {
        &self.strategy_id
    }

    /// Provenance credited, copied unchanged from
    /// [`ExecutedAllocation::pin`] — package, scenario, policy version, entry
    /// decision and management owner in one value. It is what
    /// [`crate::lot::LotLedger::open_lot`] pins a lot to, so a fill can only
    /// ever open or extend a lot under the strategy state that authorized the
    /// order.
    pub const fn pin(&self) -> &PositionPin {
        &self.pin
    }

    /// Lot the share belongs to, when the intent named one.
    pub fn lot_id(&self) -> Option<&LotId> {
        self.lot_id.as_ref()
    }

    /// Shares credited; `Σ == fill.qty` exactly.
    pub const fn allocated_qty(&self) -> Qty {
        self.allocated_qty
    }

    /// Fee credited; `Σ == fill.fee` exactly, to the minor unit.
    pub const fn allocated_fee(&self) -> Money {
        self.allocated_fee
    }

    /// Signed slippage cost, `None` when no reference price was supplied.
    pub const fn allocated_slippage(&self) -> Option<Money> {
        self.allocated_slippage
    }

    /// Rule that produced this row.
    pub const fn allocation_rule_version(&self) -> &'static str {
        self.allocation_rule_version
    }
}

/// One intent's outstanding share of a broker order.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AllocEntry {
    intent_id: IntentId,
    strategy_id: StrategyId,
    pin: PositionPin,
    lot_id: Option<LotId>,
    ordering: OrderingKey,
    target_raw: i64,
    remaining_raw: i64,
}

/// Stateful attribution for one broker order.
///
/// Built once from the order's `EXECUTED_ALLOCATION`, then fed every fill of
/// that order in arrival order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FillAllocator {
    /// The broker order this allocator is the attribution book *of*. A fill
    /// naming any other order is refused before anything moves
    /// (`GPT-AUTO-CHECK-0008` P0-1, IN-0024).
    expected_order: OrderId,
    side: Side,
    entries: Vec<AllocEntry>,
    applied: BTreeMap<FillId, Vec<VirtualFillAllocation>>,
    /// The facts each applied fill stated, in the shape
    /// [`crate::order::OrderRecord`] also keeps them. Written in the same step
    /// as `applied`, and the only thing that decides duplicate vs conflict.
    fills: FillLedger,
}

impl FillAllocator {
    /// Builds an allocator from the executed allocation of one broker order.
    ///
    /// Every row must be on the same side (they are shares of one delta), carry
    /// whole positive shares, and have a distinct intent id and ordering key —
    /// an ambiguous order would make the apportionment depend on input order
    /// (IN-0035). A non-null `lot_id` must also be distinct: two rows on one
    /// lot would divide one broker fill into two applications the lot book
    /// cannot distinguish ([`AttributionError::DuplicateLot`]).
    pub fn new(
        allocation: &[ExecutedAllocation],
        expected_order: OrderId,
    ) -> Result<FillAllocator, AttributionError> {
        let Some(first) = allocation.first() else {
            return Err(AttributionError::NoAllocation);
        };
        let side = first.side();

        let mut entries: Vec<AllocEntry> = Vec::with_capacity(allocation.len());
        for row in allocation {
            if row.side() != side {
                return Err(AttributionError::MixedSides);
            }
            if row.qty().scale() != 0 {
                return Err(AttributionError::ScaleMismatch("allocation.qty"));
            }
            if row.qty().raw() <= 0 {
                return Err(AttributionError::InvalidField {
                    field: "allocation.qty",
                    reason: "must be strictly positive",
                });
            }
            if entries
                .iter()
                .any(|seen| seen.intent_id == *row.intent_id())
            {
                return Err(AttributionError::DuplicateIntent(row.intent_id().clone()));
            }
            if entries.iter().any(|seen| seen.ordering == *row.ordering()) {
                return Err(AttributionError::AmbiguousOrdering(
                    row.ordering().stable_id.clone(),
                ));
            }
            // One lot, one manager (`STRATEGY.md`:150). Every row here is on
            // one side of one broker delta, so two rows on one lot would split
            // one broker fill into two allocations the lot book cannot tell
            // apart — an equal split replays instead of applying
            // (`GPT-AUTO-CHECK-8c-0006` P0-1).
            if let Some(lot) = row.lot_id()
                && let Some(seen) = entries
                    .iter()
                    .find(|seen| seen.lot_id.as_ref() == Some(lot))
            {
                return Err(AttributionError::DuplicateLot {
                    lot_id: lot.clone(),
                    intents: vec![seen.intent_id.clone(), row.intent_id().clone()],
                });
            }
            // The pin is what the lot book will be pinned to, and a row whose
            // pin names a different owner than the row's own strategy would
            // credit one strategy and pin another. `StrategyIntent::new`
            // already guarantees it upstream and `net_intents` is now the only
            // producer of these rows; re-checked here so the two statements a
            // row makes about who is acting are never trusted unexamined.
            if row.pin().management_owner_strategy() != row.strategy_id().as_str() {
                return Err(AttributionError::InvalidField {
                    field: "allocation.pin.management_owner_strategy",
                    reason: "must name the allocation's own strategy",
                });
            }
            entries.push(AllocEntry {
                intent_id: row.intent_id().clone(),
                strategy_id: row.strategy_id().clone(),
                pin: row.pin().clone(),
                lot_id: row.lot_id().cloned(),
                ordering: row.ordering().clone(),
                target_raw: row.qty().raw(),
                remaining_raw: row.qty().raw(),
            });
        }
        entries.sort_by(|a, b| a.ordering.cmp(&b.ordering));

        Ok(FillAllocator {
            expected_order,
            side,
            entries,
            applied: BTreeMap::new(),
            fills: FillLedger::new(),
        })
    }

    /// Broker order this allocator attributes, fixed at construction.
    pub const fn expected_order(&self) -> &OrderId {
        &self.expected_order
    }

    /// Side every row of this allocator is on.
    pub const fn side(&self) -> Side {
        self.side
    }

    /// Shares still unfilled for one intent.
    pub fn remaining(&self, intent_id: &IntentId) -> Option<Qty> {
        self.entries
            .iter()
            .find(|entry| entry.intent_id == *intent_id)
            .and_then(|entry| Qty::new(entry.remaining_raw, 0).ok())
    }

    /// `Σ` shares still unfilled across every intent.
    pub fn remaining_total_raw(&self) -> i64 {
        self.entries.iter().map(|entry| entry.remaining_raw).sum()
    }

    /// `Σ` shares the order was supposed to carry.
    pub fn target_total_raw(&self) -> i64 {
        self.entries.iter().map(|entry| entry.target_raw).sum()
    }

    /// Whether every allocated share has been filled.
    pub fn is_complete(&self) -> bool {
        self.remaining_total_raw() == 0
    }

    /// Rows already produced for a fill id, if it was applied.
    pub fn applied(&self, fill_id: &FillId) -> Option<&[VirtualFillAllocation]> {
        self.applied.get(fill_id).map(Vec::as_slice)
    }

    /// Attributes one broker fill.
    ///
    /// A repeated `fill_id` stating the same facts returns the stored rows and
    /// changes nothing; stating different facts it is
    /// [`AttributionError::FillConflict`] and, like every other refusal here,
    /// leaves the allocator untouched. A fill larger than the outstanding
    /// allocation is [`AttributionError::OverFill`].
    ///
    /// The body is validated **before** the duplicate check, because a
    /// malformed or contradictory message is not an idempotent replay of a
    /// successful one (`IMP-CODE-RULES` §7, IN-0053).
    pub fn allocate(
        &mut self,
        fill: &BrokerFill,
        reference_price: Option<Price>,
        rule: AllocationRule,
    ) -> Result<Vec<VirtualFillAllocation>, AttributionError> {
        // Identity before anything else. `STRATEGY.md` §14 attributes a fill
        // by broker order id and IN-0024 keeps the three identities — intent,
        // broker order, fill — separate, so this allocator may only ever
        // divide fills of the one order it was built for. The check is the
        // first statement in the function, ahead of the body validation, the
        // duplicate ledger and every quantity, fee, slippage and lot change:
        // a fill of another order is not a malformed fill of this one.
        if fill.order_id != self.expected_order {
            return Err(AttributionError::OrderMismatch {
                expected: self.expected_order.clone(),
                got: fill.order_id.clone(),
            });
        }
        if fill.fee.scale() != fill.price.scale() {
            return Err(AttributionError::ScaleMismatch("fill.fee"));
        }
        let incoming = FillFacts::new(fill.side, fill.qty, fill.price, fill.fee)?;

        match self.fills.check(&fill.fill_id, &incoming) {
            FillVerdict::ExactDuplicate => {
                return match self.applied.get(&fill.fill_id) {
                    Some(rows) => Ok(rows.clone()),
                    // `fills` and `applied` are written in one step and never
                    // pruned, so this pair cannot come apart. Refused rather
                    // than unwrapped: a ledger that lost its rows must not be
                    // answered with an empty attribution.
                    None => Err(AttributionError::InvalidField {
                        field: "fill_allocator.applied",
                        reason: "fill facts were recorded without their allocation rows",
                    }),
                };
            }
            FillVerdict::Conflict { differs, .. } => {
                return Err(AttributionError::FillConflict {
                    fill_id: fill.fill_id.clone(),
                    differs,
                });
            }
            FillVerdict::New => {}
        }

        if fill.side != self.side {
            return Err(AttributionError::SideMismatch {
                fill: fill.side,
                allocation: self.side,
            });
        }
        if let Some(reference) = reference_price
            && reference.scale() != fill.price.scale()
        {
            return Err(AttributionError::ScaleMismatch("reference_price"));
        }

        let outstanding = self.remaining_total_raw();
        if fill.qty.raw() > outstanding {
            return Err(AttributionError::OverFill {
                fill_id: fill.fill_id.clone(),
                fill_qty: fill.qty.raw(),
                outstanding,
            });
        }

        // Quantity: pro rata over what each intent still has outstanding.
        let weights: Vec<i64> = self
            .entries
            .iter()
            .map(|entry| entry.remaining_raw)
            .collect();
        let keys: Vec<&OrderingKey> = self.entries.iter().map(|entry| &entry.ordering).collect();
        let qty_shares = apportion(fill.qty.raw(), &weights, &keys)
            .map_err(|_| AttributionError::Apportionment("fill.qty"))?;

        // Fee: pro rata over the quantity just allocated, so a strategy that
        // received nothing pays nothing.
        let fee_shares = apportion(fill.fee.raw(), &qty_shares, &keys)
            .map_err(|_| AttributionError::Apportionment("fill.fee"))?;

        let scale = fill.price.scale();
        let mut rows: Vec<VirtualFillAllocation> = Vec::new();
        for ((entry, qty_raw), fee_raw) in self
            .entries
            .iter()
            .zip(qty_shares.iter())
            .zip(fee_shares.iter())
        {
            if *qty_raw == 0 {
                continue;
            }
            let allocated_slippage = match reference_price {
                None => None,
                Some(reference) => {
                    let per_share = match self.side {
                        Side::Buy => fill.price.raw() - reference.raw(),
                        Side::Sell => reference.raw() - fill.price.raw(),
                    };
                    let total = per_share
                        .checked_mul(*qty_raw)
                        .ok_or(AttributionError::Overflow("fill.slippage"))?;
                    Some(Money::new(total, scale)?)
                }
            };
            rows.push(VirtualFillAllocation {
                fill_id: fill.fill_id.clone(),
                intent_id: entry.intent_id.clone(),
                strategy_id: entry.strategy_id.clone(),
                pin: entry.pin.clone(),
                lot_id: entry.lot_id.clone(),
                allocated_qty: Qty::new(*qty_raw, 0)?,
                allocated_fee: Money::new(*fee_raw, scale)?,
                allocated_slippage,
                allocation_rule_version: rule.version(),
            });
        }

        // Commit only after every row was built without error. The facts and
        // the rows go in together, so the two never disagree about which fills
        // were applied.
        self.fills
            .record(fill.fill_id.clone(), incoming)
            .map_err(|_| AttributionError::InvalidField {
                field: "fill_allocator.fills",
                reason: "the fill ledger refused a fill it had just judged new",
            })?;
        for (entry, qty_raw) in self.entries.iter_mut().zip(qty_shares.iter()) {
            entry.remaining_raw -= *qty_raw;
        }
        self.applied.insert(fill.fill_id.clone(), rows.clone());
        Ok(rows)
    }
}

/// Attributes a single, complete fill against an executed allocation.
///
/// A thin wrapper over [`FillAllocator`] for the common one-fill case; the
/// conservation guarantees are identical.
pub fn allocate_fill(
    fill: &BrokerFill,
    allocation: &[ExecutedAllocation],
    expected_order: OrderId,
    reference_price: Option<Price>,
    rule: AllocationRule,
) -> Result<Vec<VirtualFillAllocation>, AttributionError> {
    let mut allocator = FillAllocator::new(allocation, expected_order)?;
    allocator.allocate(fill, reference_price, rule)
}

// ── errors ───────────────────────────────────────────────────────────────────

/// Every way fill attribution refuses. A refusal leaves the allocator unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AttributionError {
    /// No executed allocation to attribute to. A fill with nowhere to go is a
    /// reconciliation problem, not an empty result.
    #[error("no executed allocation to attribute against")]
    NoAllocation,

    /// The executed allocation mixed buys and sells; it is meant to be the
    /// split of one broker delta.
    #[error("executed allocation mixes sides")]
    MixedSides,

    /// The fill is on the other side of the allocation it was handed to.
    #[error("fill side {fill} does not match allocation side {allocation}")]
    SideMismatch {
        /// Side of the fill.
        fill: Side,
        /// Side of the allocation.
        allocation: Side,
    },

    /// Two allocation rows share an intent id.
    #[error("duplicate intent id {0} in executed allocation")]
    DuplicateIntent(IntentId),

    /// Two allocation rows share an ordering key, so the tie-break would be
    /// arbitrary (IN-0035).
    #[error("two allocation rows share ordering key {0}; order would not be deterministic")]
    AmbiguousOrdering(String),

    /// Two allocation rows name the same lot. Every row of an allocator is on
    /// one side of one broker delta, so both would receive a share of the same
    /// broker fill — and an equal split makes the two
    /// [`VirtualFillAllocation`]s identical in everything the lot book dedups
    /// on ([`crate::fill`], IN-0053), so the second is applied as a replay and
    /// the lot moves half of what the broker executed
    /// (`GPT-AUTO-CHECK-8c-0006` P0-1).
    ///
    /// [`crate::netting::net_intents`] already refuses the batch that would
    /// produce such a pair; this is the same rule at the allocator, so a
    /// hand-assembled allocation cannot reach the lot book either.
    #[error(
        "allocation rows {} name lot {lot_id}; one lot has one manager",
        .intents.iter().map(IntentId::as_str).collect::<Vec<_>>().join(", ")
    )]
    DuplicateLot {
        /// Lot both rows name.
        lot_id: LotId,
        /// The two offending rows' intents, first seen first.
        intents: Vec<IntentId>,
    },

    /// The same `fill_id` was attributed once and has now arrived stating
    /// different facts ([`crate::fill`], IN-0053). The stored rows are not
    /// returned and no allocation moves: the two statements cannot both be
    /// true, and a contradiction is a reconciliation condition rather than an
    /// idempotent success (`GPT-AUTO-CHECK-0005` P0).
    #[error("conflicting fill {fill_id}: {} differ from the fill already attributed", .differs.join(", "))]
    FillConflict {
        /// Fill id both statements claim.
        fill_id: FillId,
        /// Fields that disagree, in [`crate::fill::FILL_FACT_FIELDS`] order.
        differs: Vec<&'static str>,
    },

    /// The fill names a different broker order than the one this allocator
    /// was built for.
    ///
    /// Refused before the body is validated and before any quantity, fee,
    /// slippage or lot changes, so a cross-order fill can never become a
    /// [`VirtualFillAllocation`] and the allocator is left exactly as it was
    /// (`GPT-AUTO-CHECK-0008` P0-1). Attribution is by broker order id
    /// (`STRATEGY.md` §14) and the identities are separate by contract
    /// (IN-0024), so "the side and the quantity happen to fit" is not an
    /// attribution.
    #[error("fill belongs to order {got}, not to this allocator's order {expected}")]
    OrderMismatch {
        /// Order this allocator attributes.
        expected: OrderId,
        /// Order the fill named.
        got: OrderId,
    },

    /// The fill is larger than everything still outstanding.
    #[error("fill {fill_id} of {fill_qty} exceeds the outstanding allocation of {outstanding}")]
    OverFill {
        /// Offending fill.
        fill_id: FillId,
        /// Quantity it carried.
        fill_qty: i64,
        /// Quantity still unallocated.
        outstanding: i64,
    },

    /// A field was outside its invariant.
    #[error("{field} is invalid: {reason}")]
    InvalidField {
        /// Offending field.
        field: &'static str,
        /// What was wrong.
        reason: &'static str,
    },

    /// Two values that must live on one grid had different scales.
    #[error("scale mismatch in {0}")]
    ScaleMismatch(&'static str),

    /// Integer arithmetic would have overflowed.
    #[error("numeric overflow in {0}")]
    Overflow(&'static str),

    /// The apportionment could not be computed (no weights, or overflow).
    #[error("could not apportion {0}")]
    Apportionment(&'static str),

    /// A `stock-domain` constructor refused a value.
    #[error("domain: {0}")]
    Domain(#[from] DomainError),
}

impl From<FillFactsError> for AttributionError {
    /// Maps the shared fill-facts refusals onto this ledger's own vocabulary,
    /// so [`crate::fill`] can be the single definition without either caller
    /// inheriting the other's error type.
    fn from(err: FillFactsError) -> AttributionError {
        match err {
            FillFactsError::QtyScale => AttributionError::ScaleMismatch("fill.qty"),
            FillFactsError::QtyNotPositive => AttributionError::InvalidField {
                field: "fill.qty",
                reason: "must be strictly positive",
            },
            FillFactsError::PriceNotPositive => AttributionError::InvalidField {
                field: "fill.price",
                reason: "must be strictly positive",
            },
            FillFactsError::NegativeFee => AttributionError::InvalidField {
                field: "fill.fee",
                reason: "must not be negative",
            },
            // A broker fill states no remainder — its allocator carries the
            // outstanding quantity — so these two cannot arise here. Mapped
            // rather than ignored: a silent catch-all would hide a fact the
            // ledger started carrying.
            FillFactsError::RemainingScale => AttributionError::ScaleMismatch("fill.remaining"),
            FillFactsError::RemainingNegative => AttributionError::InvalidField {
                field: "fill.remaining",
                reason: "must not be negative",
            },
        }
    }
}
