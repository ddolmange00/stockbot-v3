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
//!
//! # A fill is applied to a lot exactly once
//!
//! Every lot carries its own [`FillLedger`] — the crate's one definition of
//! fill identity ([`crate::fill`], IN-0053), not a second one. Both
//! [`LotLedger::open_lot`] and [`LotLedger::reduce_lot`] ask it **before** any
//! quantity, cost or fee moves:
//!
//! | the lot's ledger says | what happens |
//! |---|---|
//! | [`FillVerdict::New`] | the allocation is applied and recorded |
//! | [`FillVerdict::ExactDuplicate`] | nothing moves; [`LotApplied::Replayed`] |
//! | [`FillVerdict::Conflict`] | nothing moves; [`LotError::FillConflict`] |
//!
//! Before this, the economic addition ran first and only the
//! `opened_by_fill_ids` history was deduplicated, so replaying one legitimate
//! allocation row moved a lot from 10 shares to 20 while the history still
//! showed one fill (`GPT-AUTO-CHECK-8c-0005` P0-2). Applying the same row once,
//! twice or a hundred times now lands on the same numbers, which is what
//! IN-0053 asks of a restart that re-reads the same broker tape.
//!
//! One lot takes at most one allocation row per broker fill. Two rows of the
//! same fill differ in `allocated_qty`, so a second one aimed at the same lot
//! is a [`FillVerdict::Conflict`] rather than a second slice — the lot book
//! cannot tell that case from a tampered replay, and refusing is the side that
//! moves no shares.

use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_position::{FillId, Side};
use thiserror::Error;

use crate::attribution::VirtualFillAllocation;
use crate::fill::{FillFacts, FillFactsError, FillLedger, FillVerdict};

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
    /// Every broker fill already applied to this lot, with the facts it
    /// stated. Consulted before any economic field changes, so the same fill
    /// cannot be counted twice (`GPT-AUTO-CHECK-8c-0005` P0-2).
    fills: FillLedger,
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
        facts: FillFacts,
    ) -> Result<PositionLot, LotError> {
        let qty = alloc.allocated_qty();
        let cost_basis = mul_qty_price("lot.cost_basis", qty, price)?;
        let mut fills = FillLedger::new();
        fills
            .record(alloc.fill_id().clone(), facts)
            .map_err(|_| LotError::InvalidField {
                field: "lot.fills",
                reason: "an empty fill ledger refused the fill that opens the lot",
            })?;
        Ok(PositionLot {
            lot_id,
            instrument_id,
            qty,
            cost_basis,
            avg_cost: price,
            accrued_fee: alloc.allocated_fee(),
            management_owner: alloc.pin().clone(),
            opened_by_fill_ids: vec![alloc.fill_id().clone()],
            fills,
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

    /// Every fill applied to this lot — opens and reduces — with the facts it
    /// stated. The ledger a replay is judged against.
    pub const fn fills(&self) -> &FillLedger {
        &self.fills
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

/// What one lot did with an allocation.
///
/// The two answers a caller must tell apart: a fill that moved the book, and a
/// fill the book had already counted. Both are successes — a restart that
/// re-reads the same broker tape must not error — but only the first one
/// changed anything.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum LotApplied {
    /// The allocation was new to this lot and was applied.
    Applied,
    /// This exact fill was already applied to this lot, stating the same
    /// facts. Nothing moved (`GPT-AUTO-CHECK-8c-0005` P0-2).
    Replayed,
}

/// The lots of one instrument for one account.
///
/// Each lot carries its own [`FillLedger`], so a broker fill is applied to a
/// lot exactly once however many times it is delivered. The allocator
/// ([`crate::attribution::FillAllocator`]) dedups the same fill on the way in;
/// this ledger dedups it again on the way down, because an allocation row can
/// reach a lot book from a replayed tape without passing an allocator at all.
/// It is the same definition of identity in both places ([`crate::fill`]), not
/// a second vocabulary.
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
    ///
    /// # The same fill is applied once
    ///
    /// The lot's [`FillLedger`] is consulted **before** quantity, cost or fee
    /// move. An exact replay returns [`LotApplied::Replayed`] having changed
    /// nothing, and the same `fill_id` stating different facts is
    /// [`LotError::FillConflict`] with the ledger untouched
    /// (`GPT-AUTO-CHECK-8c-0005` P0-2).
    pub fn open_lot(
        &mut self,
        alloc: &VirtualFillAllocation,
        price: Price,
    ) -> Result<LotApplied, LotError> {
        let Some(lot_id) = alloc.lot_id().cloned() else {
            return Err(LotError::MissingLotId);
        };
        let facts = fill_facts(alloc, price, Side::Buy)?;
        // The allocation's own two statements about who is acting must agree
        // before either is written into a lot.
        if alloc.pin().management_owner_strategy() != alloc.strategy_id().as_str() {
            return Err(LotError::OwnerStrategyMismatch {
                lot_id,
                pin_owner: alloc.pin().management_owner_strategy().to_string(),
                allocation_strategy: alloc.strategy_id().as_str().to_string(),
            });
        }

        let Some(index) = self.lots.iter().position(|lot| lot.lot_id == lot_id) else {
            let lot = PositionLot::open(lot_id, self.instrument_id.clone(), alloc, price, facts)?;
            self.lots.push(lot);
            return Ok(LotApplied::Applied);
        };

        let existing = &self.lots[index];
        // Ownership is asked first: a foreign pin must be refused rather than
        // answered "already applied" by a ledger that only compares the four
        // fill facts.
        let differs = existing.management_owner.differences(alloc.pin());
        if !differs.is_empty() {
            return Err(LotError::OwnerPinImmutable {
                lot_id,
                lot_owner: existing
                    .management_owner
                    .management_owner_strategy()
                    .to_string(),
                requested_owner: alloc.pin().management_owner_strategy().to_string(),
                differs,
            });
        }
        if existing.avg_cost.scale() != price.scale() {
            return Err(LotError::ScaleMismatch("lot.avg_cost"));
        }
        // Before the closed-lot guard: replaying the fill that built a lot
        // which has since been sold out must stay a no-op, not become a
        // refusal that a restart cannot get past.
        match existing.fills.check(alloc.fill_id(), &facts) {
            FillVerdict::ExactDuplicate => return Ok(LotApplied::Replayed),
            FillVerdict::Conflict { differs, .. } => {
                return Err(LotError::FillConflict {
                    lot_id,
                    fill_id: alloc.fill_id().to_string(),
                    differs,
                });
            }
            FillVerdict::New => {}
        }
        if existing.is_closed() {
            return Err(LotError::ReopenClosedLot(lot_id));
        }

        let added = mul_qty_price("lot.cost_basis", alloc.allocated_qty(), price)?;
        let new_cost = checked_add("lot.cost_basis", existing.cost_basis, added)?;
        let new_qty = Qty::new(
            existing
                .qty
                .raw()
                .checked_add(alloc.allocated_qty().raw())
                .ok_or(LotError::Overflow("lot.qty"))?,
            0,
        )?;
        let new_avg = Price::new(ceil_div(new_cost.raw(), new_qty.raw()), price.scale())?;
        let new_fee = checked_add(
            "lot.accrued_fee",
            existing.accrued_fee,
            alloc.allocated_fee(),
        )?;

        let lot = &mut self.lots[index];
        lot.qty = new_qty;
        lot.cost_basis = new_cost;
        lot.avg_cost = new_avg;
        lot.accrued_fee = new_fee;
        lot.opened_by_fill_ids.push(alloc.fill_id().clone());
        lot.fills
            .record(alloc.fill_id().clone(), facts)
            .map_err(|_| LotError::InvalidField {
                field: "lot.fills",
                reason: "the lot ledger refused a fill it had just judged new",
            })?;
        Ok(LotApplied::Applied)
    }

    /// Applies a SELL allocation to one lot.
    ///
    /// Selling more than the lot holds is [`LotError::ReduceExceedsLot`] and the
    /// ledger is unchanged — the surplus is a reconciliation question, not a
    /// negative lot. Reaching zero closes the lot; the row stays for history.
    ///
    /// The input is the allocation row rather than a bare `(lot_id, qty)` pair
    /// for one reason: a reduce needs a fill identity too. Without it a
    /// replayed sell tape would sell the same shares twice, which is the
    /// mirror of `GPT-AUTO-CHECK-8c-0005` P0-2. The lot's [`FillLedger`] is
    /// asked before the quantity moves, and `price` is the execution price the
    /// broker stated — it is part of the fill's identity, not of the reduce
    /// arithmetic, which removes `qty × avg_cost` exactly as before.
    ///
    /// # One lot, one manager — on the way down as well
    ///
    /// A reduce is asked exactly what [`LotLedger::open_lot`] asks, in the
    /// same order and before anything moves: the allocation's own two
    /// statements about who is acting must agree, and the pin must equal the
    /// lot's on all eight axes ([`PositionPin::differences`]).
    ///
    /// `StrategyIntent::new` only binds a pin to *its own* intent's strategy,
    /// so netting and attribution will legitimately produce a well-formed W07
    /// SELL allocation naming a `lot_id` that belongs to W01. Selling it would
    /// be a second manager taking shares out of another strategy's lot, which
    /// IN-0025 forbids and which no later check would catch — the quantity is
    /// gone and the lot still reads as W01's (`GPT-AUTO-CHECK-0009` P0).
    /// `STRATEGY.md` §14 gives the same rule for the pin as a whole: an open
    /// position's provenance never migrates implicitly, so a same-strategy
    /// allocation carrying a newer package or scenario is refused here too and
    /// the caller opens a new lot instead.
    pub fn reduce_lot(
        &mut self,
        alloc: &VirtualFillAllocation,
        price: Price,
    ) -> Result<LotApplied, LotError> {
        let Some(lot_id) = alloc.lot_id().cloned() else {
            return Err(LotError::MissingLotId);
        };
        let facts = fill_facts(alloc, price, Side::Sell)?;
        if alloc.pin().management_owner_strategy() != alloc.strategy_id().as_str() {
            return Err(LotError::OwnerStrategyMismatch {
                lot_id,
                pin_owner: alloc.pin().management_owner_strategy().to_string(),
                allocation_strategy: alloc.strategy_id().as_str().to_string(),
            });
        }
        let qty = alloc.allocated_qty();
        let Some(index) = self.lots.iter().position(|lot| lot.lot_id == lot_id) else {
            return Err(LotError::UnknownLot(lot_id));
        };
        let existing = &self.lots[index];
        // Ownership first, exactly as on the way up: a foreign pin must be
        // refused rather than answered by the fill ledger, which compares the
        // fill's facts and knows nothing about who owns the lot.
        let differs = existing.management_owner.differences(alloc.pin());
        if !differs.is_empty() {
            return Err(LotError::OwnerPinImmutable {
                lot_id,
                lot_owner: existing
                    .management_owner
                    .management_owner_strategy()
                    .to_string(),
                requested_owner: alloc.pin().management_owner_strategy().to_string(),
                differs,
            });
        }
        if existing.avg_cost.scale() != price.scale() {
            return Err(LotError::ScaleMismatch("lot.avg_cost"));
        }
        match existing.fills.check(alloc.fill_id(), &facts) {
            FillVerdict::ExactDuplicate => return Ok(LotApplied::Replayed),
            FillVerdict::Conflict { differs, .. } => {
                return Err(LotError::FillConflict {
                    lot_id,
                    fill_id: alloc.fill_id().to_string(),
                    differs,
                });
            }
            FillVerdict::New => {}
        }
        if qty.raw() > existing.qty.raw() {
            return Err(LotError::ReduceExceedsLot {
                lot_id,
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
        lot.fills
            .record(alloc.fill_id().clone(), facts)
            .map_err(|_| LotError::InvalidField {
                field: "lot.fills",
                reason: "the lot ledger refused a fill it had just judged new",
            })?;
        Ok(LotApplied::Applied)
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

// ── fill identity ───────────────────────────────────────────────────

/// The five facts an allocation states about its broker fill, on the crate's
/// one definition of fill identity ([`crate::fill`]).
///
/// `side` is the direction being applied — the allocation row carries a lot and
/// a quantity, not a side — so one `fill_id` cannot be counted once as a buy and
/// once as a sell.
///
/// `order_id` is the allocation's own
/// [`VirtualFillAllocation::order_id`], so a lot dedups on the broker order as
/// well as on the fill: two different orders claiming one `fill_id` are a
/// contradiction by the frozen definition, and a lot that could not see that
/// axis answered the second one [`LotApplied::Replayed`] and left the shares
/// out of the book entirely (`GPT-AUTO-CHECK-8c-0009` P0-4).
///
/// `remaining` stays unstated: an allocation row is a share of one broker
/// fill and knows nothing about what the order has left to work — that number
/// belongs to [`crate::order::OrderRecord`].
fn fill_facts(
    alloc: &VirtualFillAllocation,
    price: Price,
    side: Side,
) -> Result<FillFacts, LotError> {
    let facts = FillFacts::stated(
        side,
        alloc.allocated_qty(),
        price,
        Some(alloc.allocated_fee()),
        Some(alloc.order_id().clone()),
        None,
    )?;
    if alloc.allocated_fee().scale() != price.scale() {
        return Err(LotError::ScaleMismatch("allocation.allocated_fee"));
    }
    Ok(facts)
}

// ── pin comparison ────────────────────────────────────────────────────────────

/// Every field of a [`PositionPin`], in the order
/// [`LotError::OwnerPinImmutable`] reports them.
///
/// It is `stock-domain`'s own list rather than a copy: the pin's fields are
/// private there, so the exhaustive destructure that refuses to build until a
/// new axis is placed lives beside them, in
/// [`PositionPin::differences`](stock_domain::package::PositionPin::differences).
pub const PIN_FIELDS: [&str; 8] = stock_domain::package::POSITION_PIN_FIELDS;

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

    /// The same `fill_id` was already applied to this lot and now states
    /// different facts ([`crate::fill`], IN-0053). Neither statement is
    /// adopted and the lot is untouched: the two cannot both be true, so
    /// broker truth is re-established before either moves a share
    /// (`GPT-AUTO-CHECK-8c-0005` P0-2).
    #[error(
        "conflicting fill {fill_id} on lot {lot_id}: {} differ from the fill already applied",
        .differs.join(", ")
    )]
    FillConflict {
        /// Lot that was left unchanged.
        lot_id: LotId,
        /// Fill id both statements claim.
        fill_id: String,
        /// Fields that disagree, in [`crate::fill::FILL_FACT_FIELDS`] order.
        differs: Vec<&'static str>,
    },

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

impl From<FillFactsError> for LotError {
    /// Maps the shared fill-facts refusals onto this ledger's own field names,
    /// so [`crate::fill`] stays the single definition without the lot book
    /// inheriting a foreign error type.
    fn from(err: FillFactsError) -> LotError {
        match err {
            FillFactsError::QtyScale => LotError::ScaleMismatch("allocation.allocated_qty"),
            FillFactsError::QtyNotPositive => LotError::InvalidField {
                field: "allocation.allocated_qty",
                reason: "must be strictly positive",
            },
            FillFactsError::PriceNotPositive => LotError::InvalidField {
                field: "allocation.price",
                reason: "must be strictly positive",
            },
            FillFactsError::NegativeFee => LotError::InvalidField {
                field: "allocation.allocated_fee",
                reason: "must not be negative",
            },
            // An allocation row states no remainder, so these two cannot
            // arise here; mapped rather than swallowed by a catch-all.
            FillFactsError::RemainingScale => LotError::ScaleMismatch("allocation.remaining"),
            FillFactsError::RemainingNegative => LotError::InvalidField {
                field: "allocation.remaining",
                reason: "must not be negative",
            },
        }
    }
}
