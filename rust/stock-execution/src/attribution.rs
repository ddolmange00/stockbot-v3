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
//! # Partial fills and duplicates
//!
//! [`FillAllocator`] carries `remaining_by_intent` across fills, so a broker
//! order that arrives as several fills is allocated in order without the caller
//! tracking anything. A fill id that has already been applied returns its
//! **stored** rows and changes no state (`IMP-CODE-RULES` §7: an already
//! successful key returns the existing result). A fill beyond the outstanding
//! allocation is [`AttributionError::OverFill`] — never a silent extra share.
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
use stock_domain::time::OrderingKey;
use stock_position::{FillId, OrderId, Side};
use thiserror::Error;

use crate::lot::LotId;
use crate::netting::{ExecutedAllocation, IntentId, StrategyId, apportion};

/// The broker's own truth about one execution: account × instrument net, with
/// no strategy in it.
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
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct VirtualFillAllocation {
    /// Broker fill this row came from.
    pub fill_id: FillId,
    /// Intent that carried the share; the join key back to
    /// `INTENT_ATTRIBUTION`.
    pub intent_id: IntentId,
    /// Strategy credited.
    pub strategy_id: StrategyId,
    /// Immutable scenario revision credited.
    pub scenario_revision: u32,
    /// Lot the share belongs to, when the intent named one.
    pub lot_id: Option<LotId>,
    /// Shares credited; `Σ == fill.qty` exactly.
    pub allocated_qty: Qty,
    /// Fee credited; `Σ == fill.fee` exactly, to the minor unit.
    pub allocated_fee: Money,
    /// Signed slippage cost, `None` when no reference price was supplied.
    pub allocated_slippage: Option<Money>,
    /// Rule that produced this row.
    pub allocation_rule_version: &'static str,
}

/// One intent's outstanding share of a broker order.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AllocEntry {
    intent_id: IntentId,
    strategy_id: StrategyId,
    scenario_revision: u32,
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
    side: Side,
    entries: Vec<AllocEntry>,
    applied: BTreeMap<FillId, Vec<VirtualFillAllocation>>,
}

impl FillAllocator {
    /// Builds an allocator from the executed allocation of one broker order.
    ///
    /// Every row must be on the same side (they are shares of one delta), carry
    /// whole positive shares, and have a distinct intent id and ordering key —
    /// an ambiguous order would make the apportionment depend on input order
    /// (IN-0035).
    pub fn new(allocation: &[ExecutedAllocation]) -> Result<FillAllocator, AttributionError> {
        let Some(first) = allocation.first() else {
            return Err(AttributionError::NoAllocation);
        };
        let side = first.side;

        let mut entries: Vec<AllocEntry> = Vec::with_capacity(allocation.len());
        for row in allocation {
            if row.side != side {
                return Err(AttributionError::MixedSides);
            }
            if row.qty.scale() != 0 {
                return Err(AttributionError::ScaleMismatch("allocation.qty"));
            }
            if row.qty.raw() <= 0 {
                return Err(AttributionError::InvalidField {
                    field: "allocation.qty",
                    reason: "must be strictly positive",
                });
            }
            if entries.iter().any(|seen| seen.intent_id == row.intent_id) {
                return Err(AttributionError::DuplicateIntent(row.intent_id.clone()));
            }
            if entries.iter().any(|seen| seen.ordering == row.ordering) {
                return Err(AttributionError::AmbiguousOrdering(
                    row.ordering.stable_id.clone(),
                ));
            }
            entries.push(AllocEntry {
                intent_id: row.intent_id.clone(),
                strategy_id: row.strategy_id.clone(),
                scenario_revision: row.scenario_revision,
                lot_id: row.lot_id.clone(),
                ordering: row.ordering.clone(),
                target_raw: row.qty.raw(),
                remaining_raw: row.qty.raw(),
            });
        }
        entries.sort_by(|a, b| a.ordering.cmp(&b.ordering));

        Ok(FillAllocator {
            side,
            entries,
            applied: BTreeMap::new(),
        })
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
    /// A repeated `fill_id` returns the stored rows and changes nothing. A fill
    /// larger than the outstanding allocation is refused and, like every other
    /// refusal here, leaves the allocator untouched.
    pub fn allocate(
        &mut self,
        fill: &BrokerFill,
        reference_price: Option<Price>,
        rule: AllocationRule,
    ) -> Result<Vec<VirtualFillAllocation>, AttributionError> {
        if let Some(existing) = self.applied.get(&fill.fill_id) {
            return Ok(existing.clone());
        }
        if fill.side != self.side {
            return Err(AttributionError::SideMismatch {
                fill: fill.side,
                allocation: self.side,
            });
        }
        if fill.qty.scale() != 0 {
            return Err(AttributionError::ScaleMismatch("fill.qty"));
        }
        if fill.qty.raw() <= 0 {
            return Err(AttributionError::InvalidField {
                field: "fill.qty",
                reason: "must be strictly positive",
            });
        }
        if fill.price.raw() <= 0 {
            return Err(AttributionError::InvalidField {
                field: "fill.price",
                reason: "must be strictly positive",
            });
        }
        if fill.fee.scale() != fill.price.scale() {
            return Err(AttributionError::ScaleMismatch("fill.fee"));
        }
        if fill.fee.raw() < 0 {
            return Err(AttributionError::InvalidField {
                field: "fill.fee",
                reason: "must not be negative",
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
                scenario_revision: entry.scenario_revision,
                lot_id: entry.lot_id.clone(),
                allocated_qty: Qty::new(*qty_raw, 0)?,
                allocated_fee: Money::new(*fee_raw, scale)?,
                allocated_slippage,
                allocation_rule_version: rule.version(),
            });
        }

        // Commit only after every row was built without error.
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
    reference_price: Option<Price>,
    rule: AllocationRule,
) -> Result<Vec<VirtualFillAllocation>, AttributionError> {
    let mut allocator = FillAllocator::new(allocation)?;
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
