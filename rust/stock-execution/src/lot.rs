//! Position lots — attribution, not a net number.
//!
//! Source: `plan/impl/IMP-40-LIFECYCLE.md` §14 ("broker net position과 lot
//! attribution을 구분") and its 금지 list: *"lot attribution 없이 net position만
//! 관리 금지"* and *"open position을 최신 package로 자동 migrate 금지"*.
//!
//! A broker reports one net quantity per account × instrument. That number is
//! the truth about the *account*; it says nothing about which strategy, which
//! scenario revision and which package entered which share. This module keeps
//! the second book:
//!
//! * [`PositionLot`] — one lot, pinned at open to exactly one
//!   [`PositionPin`], which carries both the strategy-package axis
//!   (`strategy_package_id`/`package_hash`/`package_version`) and the scenario
//!   axis (`scenario_id`/`scenario_revision`) that `IMP-40` §14 names
//!   separately. Reusing it avoids declaring a second pin vocabulary
//!   (`IMP-CODE-RULES` §1).
//! * [`LotLedger`] — the lots for one instrument, plus
//!   [`LotLedger::reconcile_net`], which *compares* the lot sum against broker
//!   truth and refuses to guess. A difference is an
//!   [`LotReconcile::Diverged`] handed to the reconcile/orphan layer
//!   (`IMP-40` §18): assigning a stray share to a strategy here would be the
//!   forbidden "임의 strategy owner 할당".
//!
//! # The owner never moves, and is never chosen
//!
//! There is no API that rewrites [`PositionLot::management_owner`], and none
//! that *supplies* it either: a lot is opened from a
//! [`VirtualFillAllocation`] alone and pinned to the provenance that
//! allocation carries, which came unchanged from the
//! [`crate::netting::StrategyIntent`] the broker delta was authorized by.
//! Applying an allocation whose pin differs from the lot's — in any of the
//! eight [`PIN_FIELDS`], not just the strategy name — is
//! [`LotError::OwnerPinImmutable`] and the ledger is left untouched; a new
//! package opens a **new lot** under a new id, side by side with the old one.
//! That is the whole of "no auto-migrate": not a policy, an absent function.
//!
//! # Rounding
//!
//! `cost_basis` is the exact integer sum of `allocated_qty × price` and is the
//! only quantity arithmetic is done on. `avg_cost` is derived for display as
//! `ceil(cost_basis / qty)` on the price grid — the same convention
//! `stock_position::PositionState::avg_price` uses, so the two books round
//! identically and never disagree by one tick. A reduce keeps `avg_cost` and
//! removes `qty × avg_cost` from the basis, again as the position reducer does.
//!
//! Fees are **not** folded into `avg_cost`: they are accumulated separately in
//! [`PositionLot::accrued_fee`] so a cost basis stays a price fact and a fee
//! stays a cost fact.

use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_position::FillId;
use thiserror::Error;

use crate::attribution::VirtualFillAllocation;

/// Stable lot identifier.
///
/// A lot is the attribution unit: `VIRTUAL_FILL_ALLOCATION.lot_id`
/// (`STRATEGY.md` §14) points here.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct LotId(String);

impl LotId {
    /// Rejects a blank id — a lot attributed to a blank string is unattributed.
    pub fn new(id: impl Into<String>) -> Result<LotId, LotError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(LotError::BlankField("lot_id"));
        }
        Ok(LotId(id))
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for LotId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One attributed lot (`IMP-40-LIFECYCLE.md` §14).
///
/// Fields are private and every mutation goes through [`LotLedger`], so the
/// pin cannot be rewritten and `qty`/`cost_basis`/`avg_cost` cannot drift apart.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PositionLot {
    lot_id: LotId,
    instrument_id: InstrumentId,
    qty: Qty,
    cost_basis: Money,
    avg_cost: Price,
    accrued_fee: Money,
    management_owner: PositionPin,
    opened_by_fill_ids: Vec<FillId>,
}

impl PositionLot {
    /// Opens a lot from one fill allocation.
    ///
    /// There is **no** public constructor and no pin parameter: a lot's
    /// `management_owner`, its id and the fill that opened it all come from
    /// `alloc`, so a lot cannot be created under a pin the fill did not carry
    /// (`GPT-AUTO-CHECK-8c-0004` P0-2). [`LotLedger::open_lot`] is the only
    /// caller and has already validated the quantity, the price and the
    /// allocation's own owner consistency, which is why nothing is re-checked
    /// here.
    ///
    /// `cost_basis` is computed as `qty × price`; a later accumulation keeps
    /// the exact sum and re-derives `avg_cost` from it.
    fn open(
        lot_id: LotId,
        instrument_id: InstrumentId,
        alloc: &VirtualFillAllocation,
        price: Price,
    ) -> Result<PositionLot, LotError> {
        let qty = alloc.allocated_qty;
        let cost_basis = mul_qty_price("lot.cost_basis", qty, price)?;
        Ok(PositionLot {
            lot_id,
            instrument_id,
            qty,
            cost_basis,
            avg_cost: price,
            accrued_fee: alloc.allocated_fee,
            management_owner: alloc.pin.clone(),
            opened_by_fill_ids: vec![alloc.fill_id.clone()],
        })
    }

    /// Lot id.
    pub const fn lot_id(&self) -> &LotId {
        &self.lot_id
    }

    /// Instrument the lot is in.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Shares held; zero once the lot is closed.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Exact integer cost of the shares held.
    pub const fn cost_basis(&self) -> Money {
        self.cost_basis
    }

    /// Displayed cost per share, `ceil(cost_basis / qty)`.
    pub const fn avg_cost(&self) -> Price {
        self.avg_cost
    }

    /// Fees attributed to this lot, never folded into [`Self::avg_cost`].
    pub const fn accrued_fee(&self) -> Money {
        self.accrued_fee
    }

    /// The pin fixed at open. There is no setter (`IMP-40` 금지: no auto-migrate).
    pub const fn management_owner(&self) -> &PositionPin {
        &self.management_owner
    }

    /// Broker fills that built this lot, in application order.
    pub fn opened_by_fill_ids(&self) -> &[FillId] {
        &self.opened_by_fill_ids
    }

    /// A lot reduced to zero shares. It stays in the ledger as history.
    pub const fn is_closed(&self) -> bool {
        self.qty.raw() == 0
    }
}

/// The result of comparing the lot book against broker truth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LotReconcile {
    /// `Σ open lot qty == broker net`.
    Matched,
    /// They differ by `diff = broker_net − Σ open lot qty`.
    ///
    /// Nothing is assigned: a positive difference is a broker-only holding for
    /// the orphan path (`IMP-40` §18) and a negative one is a local book ahead
    /// of the broker. Both are for the reconcile layer to resolve with
    /// attribution, not for this module to invent.
    Diverged {
        /// Signed difference in whole shares.
        diff: Qty,
    },
}

/// The lots of one instrument for one account.
///
/// Duplicate-fill protection lives in [`crate::attribution::FillAllocator`],
/// which is the single place a broker fill becomes allocations. The ledger
/// applies what it is handed; there is no second idempotency vocabulary here.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LotLedger {
    instrument_id: InstrumentId,
    lots: Vec<PositionLot>,
}

impl LotLedger {
    /// An empty ledger for one instrument.
    pub fn new(instrument_id: InstrumentId) -> LotLedger {
        LotLedger {
            instrument_id,
            lots: Vec::new(),
        }
    }

    /// Instrument this ledger covers.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Every lot, open and closed, in the order they were first opened.
    pub fn lots(&self) -> &[PositionLot] {
        &self.lots
    }

    /// One lot by id.
    pub fn lot(&self, lot_id: &LotId) -> Option<&PositionLot> {
        self.lots.iter().find(|lot| lot.lot_id == *lot_id)
    }

    /// Applies a BUY allocation: a new lot, or more shares on an existing one.
    ///
    /// The allocation must name a lot ([`LotError::MissingLotId`]) — a buy with
    /// nowhere to attribute itself is exactly the "net position only" book
    /// `IMP-40` §14 forbids.
    ///
    /// # The pin is read, never supplied
    ///
    /// The lot is pinned to [`VirtualFillAllocation::pin`] — the provenance the
    /// broker delta was actually authorized under, carried here unchanged from
    /// the [`crate::netting::StrategyIntent`]. There is no `owner_pin`
    /// argument, so a real filled lot cannot be pinned to a scenario revision
    /// or package build that did not produce the fill
    /// (`GPT-AUTO-CHECK-8c-0004` P0-2); matching the strategy *name* was never
    /// enough, because the wrong owner would then be immutable for the life of
    /// the lot.
    ///
    /// On an existing lot every pin field must match. Any difference is
    /// [`LotError::OwnerPinImmutable`], which names the fields that differ, and
    /// nothing changes; the caller opens a new lot id instead, which is what a
    /// package upgrade must do.
    pub fn open_lot(
        &mut self,
        alloc: &VirtualFillAllocation,
        price: Price,
    ) -> Result<(), LotError> {
        let Some(lot_id) = alloc.lot_id.clone() else {
            return Err(LotError::MissingLotId);
        };
        if alloc.allocated_qty.scale() != 0 {
            return Err(LotError::ScaleMismatch("allocation.allocated_qty"));
        }
        if alloc.allocated_qty.raw() <= 0 {
            return Err(LotError::InvalidField {
                field: "allocation.allocated_qty",
                reason: "must be strictly positive",
            });
        }
        if price.raw() <= 0 {
            return Err(LotError::InvalidField {
                field: "allocation.price",
                reason: "must be strictly positive",
            });
        }
        if alloc.allocated_fee.scale() != price.scale() {
            return Err(LotError::ScaleMismatch("allocation.allocated_fee"));
        }
        // The allocation's own two statements about who is acting must agree
        // before either is written into a lot.
        if alloc.pin.management_owner_strategy != alloc.strategy_id.as_str() {
            return Err(LotError::OwnerStrategyMismatch {
                lot_id,
                pin_owner: alloc.pin.management_owner_strategy.clone(),
                allocation_strategy: alloc.strategy_id.as_str().to_string(),
            });
        }

        let Some(index) = self.lots.iter().position(|lot| lot.lot_id == lot_id) else {
            let lot = PositionLot::open(lot_id, self.instrument_id.clone(), alloc, price)?;
            self.lots.push(lot);
            return Ok(());
        };

        let existing = &self.lots[index];
        let differs = pin_differences(&existing.management_owner, &alloc.pin);
        if !differs.is_empty() {
            return Err(LotError::OwnerPinImmutable {
                lot_id,
                lot_owner: existing.management_owner.management_owner_strategy.clone(),
                requested_owner: alloc.pin.management_owner_strategy.clone(),
                differs,
            });
        }
        if existing.is_closed() {
            return Err(LotError::ReopenClosedLot(lot_id));
        }
        if existing.avg_cost.scale() != price.scale() {
            return Err(LotError::ScaleMismatch("lot.avg_cost"));
        }

        let added = mul_qty_price("lot.cost_basis", alloc.allocated_qty, price)?;
        let new_cost = checked_add("lot.cost_basis", existing.cost_basis, added)?;
        let new_qty = Qty::new(
            existing
                .qty
                .raw()
                .checked_add(alloc.allocated_qty.raw())
                .ok_or(LotError::Overflow("lot.qty"))?,
            0,
        )?;
        let new_avg = Price::new(ceil_div(new_cost.raw(), new_qty.raw()), price.scale())?;
        let new_fee = checked_add("lot.accrued_fee", existing.accrued_fee, alloc.allocated_fee)?;

        let lot = &mut self.lots[index];
        lot.qty = new_qty;
        lot.cost_basis = new_cost;
        lot.avg_cost = new_avg;
        lot.accrued_fee = new_fee;
        if !lot.opened_by_fill_ids.contains(&alloc.fill_id) {
            lot.opened_by_fill_ids.push(alloc.fill_id.clone());
        }
        Ok(())
    }

    /// Applies a SELL allocation to one lot.
    ///
    /// Selling more than the lot holds is [`LotError::ReduceExceedsLot`] and the
    /// ledger is unchanged — the surplus is a reconciliation question, not a
    /// negative lot. Reaching zero closes the lot; the row stays for history.
    pub fn reduce_lot(&mut self, lot_id: &LotId, qty: Qty) -> Result<(), LotError> {
        if qty.scale() != 0 {
            return Err(LotError::ScaleMismatch("reduce.qty"));
        }
        if qty.raw() <= 0 {
            return Err(LotError::InvalidField {
                field: "reduce.qty",
                reason: "must be strictly positive",
            });
        }
        let Some(index) = self.lots.iter().position(|lot| lot.lot_id == *lot_id) else {
            return Err(LotError::UnknownLot(lot_id.clone()));
        };
        let existing = &self.lots[index];
        if qty.raw() > existing.qty.raw() {
            return Err(LotError::ReduceExceedsLot {
                lot_id: lot_id.clone(),
                held: existing.qty.raw(),
                requested: qty.raw(),
            });
        }

        let sold = mul_qty_price("reduce.sold_cost", qty, existing.avg_cost)?;
        let new_qty = Qty::new(existing.qty.raw() - qty.raw(), 0)?;
        let new_cost = if new_qty.raw() == 0 {
            Money::new(0, existing.cost_basis.scale())?
        } else {
            Money::new(
                (existing.cost_basis.raw() - sold.raw()).max(0),
                existing.cost_basis.scale(),
            )?
        };

        let lot = &mut self.lots[index];
        lot.qty = new_qty;
        lot.cost_basis = new_cost;
        Ok(())
    }

    /// `Σ` open lot quantity, in whole shares.
    pub fn net_position(&self) -> Result<Qty, LotError> {
        let mut total: i64 = 0;
        for lot in &self.lots {
            total = total
                .checked_add(lot.qty.raw())
                .ok_or(LotError::Overflow("ledger.net_position"))?;
        }
        Ok(Qty::new(total, 0)?)
    }

    /// Compares the lot book against broker truth without touching either.
    pub fn reconcile_net(&self, broker_net: Qty) -> Result<LotReconcile, LotError> {
        if broker_net.scale() != 0 {
            return Err(LotError::ScaleMismatch("reconcile.broker_net"));
        }
        let local = self.net_position()?;
        let diff = broker_net
            .raw()
            .checked_sub(local.raw())
            .ok_or(LotError::Overflow("reconcile.diff"))?;
        if diff == 0 {
            return Ok(LotReconcile::Matched);
        }
        Ok(LotReconcile::Diverged {
            diff: Qty::new(diff, 0)?,
        })
    }
}

// ── pin comparison ───────────────────────────────────────────────────────────

/// Every field of a [`PositionPin`], in the order
/// [`LotError::OwnerPinImmutable`] reports them.
///
/// The list is exhaustive on purpose: a pin field added to `stock-domain` and
/// forgotten here would silently become migratable, which is the exact failure
/// `IMP-40` §14 forbids. The comparison destructures the pin, so the compiler
/// refuses to build until the new field is placed.
pub const PIN_FIELDS: [&str; 8] = [
    "strategy_package_id",
    "package_hash",
    "package_version",
    "scenario_id",
    "scenario_revision",
    "position_policy_version",
    "entry_decision_id",
    "management_owner_strategy",
];

/// The pin fields on which `lot` and `incoming` disagree, in [`PIN_FIELDS`]
/// order. Empty means the two pins are the same fact.
fn pin_differences(lot: &PositionPin, incoming: &PositionPin) -> Vec<&'static str> {
    let PositionPin {
        strategy_package_id,
        package_hash,
        package_version,
        scenario_id,
        scenario_revision,
        position_policy_version,
        entry_decision_id,
        management_owner_strategy,
    } = lot;

    let mut differs = Vec::new();
    for (index, same) in [
        *strategy_package_id == incoming.strategy_package_id,
        *package_hash == incoming.package_hash,
        *package_version == incoming.package_version,
        *scenario_id == incoming.scenario_id,
        *scenario_revision == incoming.scenario_revision,
        *position_policy_version == incoming.position_policy_version,
        *entry_decision_id == incoming.entry_decision_id,
        *management_owner_strategy == incoming.management_owner_strategy,
    ]
    .into_iter()
    .enumerate()
    {
        if !same {
            differs.push(PIN_FIELDS[index]);
        }
    }
    differs
}

// ── arithmetic ───────────────────────────────────────────────────────────────

/// `qty × price` on the price grid — exact integer product, whole shares only.
fn mul_qty_price(field: &'static str, qty: Qty, price: Price) -> Result<Money, LotError> {
    if qty.scale() != 0 {
        return Err(LotError::ScaleMismatch(field));
    }
    let raw = price
        .raw()
        .checked_mul(qty.raw())
        .ok_or(LotError::Overflow(field))?;
    Ok(Money::new(raw, price.scale())?)
}

/// `a + b` at a shared scale.
fn checked_add(field: &'static str, a: Money, b: Money) -> Result<Money, LotError> {
    if a.scale() != b.scale() {
        return Err(LotError::ScaleMismatch(field));
    }
    let raw = a
        .raw()
        .checked_add(b.raw())
        .ok_or(LotError::Overflow(field))?;
    Ok(Money::new(raw, a.scale())?)
}

/// `ceil(num / den)` for a positive denominator.
fn ceil_div(num: i64, den: i64) -> i64 {
    if den <= 0 {
        return 0;
    }
    // Truncation toward zero is already the ceiling for a negative numerator.
    if num > 0 {
        (num + den - 1) / den
    } else {
        num / den
    }
}

// ── errors ───────────────────────────────────────────────────────────────────

/// Every way the lot ledger refuses. A refusal never mutates the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LotError {
    /// A required identifier was blank.
    #[error("{0} must not be blank")]
    BlankField(&'static str),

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

    /// A fill allocation carried no lot id, so it cannot be attributed.
    #[error("allocation has no lot_id; a net-position-only book is forbidden")]
    MissingLotId,

    /// The lot is not in this ledger.
    #[error("unknown lot {0}")]
    UnknownLot(LotId),

    /// The applied pin differs from the lot's. The lot is untouched: an open
    /// position is never migrated to a newer package (`IMP-40` 금지).
    ///
    /// `differs` names every pin field that disagrees, because the dangerous
    /// case is the one where the two owners read the same — same strategy,
    /// other scenario revision or other package build
    /// (`GPT-AUTO-CHECK-8c-0004` P0-2).
    #[error(
        "lot {lot_id} is owned by {lot_owner}; {requested_owner} may not take it over ({} differ)",
        .differs.join(", ")
    )]
    OwnerPinImmutable {
        /// Lot that was left unchanged.
        lot_id: LotId,
        /// Strategy pinned at open.
        lot_owner: String,
        /// Strategy that tried to apply.
        requested_owner: String,
        /// Pin fields that disagree, in [`PIN_FIELDS`] order.
        differs: Vec<&'static str>,
    },

    /// The pin and the allocation disagree about which strategy is acting.
    #[error(
        "pin owner {pin_owner} does not match allocation strategy {allocation_strategy} for lot {lot_id}"
    )]
    OwnerStrategyMismatch {
        /// Lot in question.
        lot_id: LotId,
        /// `PositionPin::management_owner_strategy`.
        pin_owner: String,
        /// `VirtualFillAllocation::strategy_id`.
        allocation_strategy: String,
    },

    /// A closed lot cannot take new shares; open a new lot id.
    #[error("lot {0} is closed")]
    ReopenClosedLot(LotId),

    /// A reduce asked for more than the lot holds.
    #[error("lot {lot_id} holds {held} shares; cannot reduce by {requested}")]
    ReduceExceedsLot {
        /// Lot that was left unchanged.
        lot_id: LotId,
        /// Shares held.
        held: i64,
        /// Shares requested.
        requested: i64,
    },

    /// A `stock-domain` constructor refused a value.
    #[error("domain: {0}")]
    Domain(#[from] DomainError),
}
