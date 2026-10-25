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
//! # Economic ownership and intervention
//!
//! `for_book` isolates SHADOW, MANUAL_TOSS, AUTO_LIVE and MANUAL_LIVE.
//! Action actor travels independently on allocations. An AUTO_LIVE human fill
//! freezes the pre-fill lot as an autonomous continuation; actual AUTO fills
//! after that point do not advance it. The pinned policy must be replayed with
//! the continuation inventory and original decision tape, then its realistic
//! shadow fills are applied through the same allocator and lot arithmetic.
//! `strategy_realized_pnl` refuses to call an uncontinued human exit autonomous.
//! Actual P&L belongs only to `lots`; continuations are comparison-only. Their
//! difference is reported only after both paths close, never posted as cash.
//! Legacy `new` ledgers remain unclassified and cannot publish book P&L.
//!
//! # Capital actions (LIVE-12)
//!
//! A split, reverse split or bonus issue re-bases every open lot by one share factor
//! ([`LotLedger::apply_corporate_action`]): `qty × q` whole shares, the average re-derived
//! from the cost (never `avg / q`), fees and realized P&L unchanged, and the lot's fills
//! left as the broker stated them. The cost of a fraction of a share stays in the book as
//! [`PositionLot::in_lieu_pending`] — still deployed money — until the cash in lieu
//! arrives; it is not released at the action, because the amount paid is not known yet.
//! Per-lot rounding must agree with the broker's account-level rounding: an action that
//! leaves a share the lots cannot attribute (two 3-share lots at 1:2 keep 1 + 1, the broker
//! holds 3) is refused ([`LotError::CorporateActionLeftover`]) — assigning that share to a
//! strategy is the forbidden "임의 strategy owner 할당".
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

use std::collections::BTreeMap;

use stock_domain::error::DomainError;
use stock_domain::human::{ActionActor, EconomicBook, InterventionStatus};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_position::{FillId, OrderId, QtyFactor, Side};
use thiserror::Error;

use crate::attribution::{AllocationRule, BrokerFill, FillAllocator, VirtualFillAllocation};
use crate::fill::{FillFacts, FillFactsError, FillLedger, FillVerdict};
use crate::fill_model::{Arm, FillOutcome};
use crate::netting::{StrategyIntent, net_intents};
use crate::shadow::ModelVersions;

/// Stable lot identifier.
///
/// A lot is the attribution unit: `VIRTUAL_FILL_ALLOCATION.lot_id`
/// (`STRATEGY.md` §14) points here.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct LotId(String);

impl TryFrom<String> for LotId {
    type Error = LotError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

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
    entry_fee_basis: Money,
    realized_pnl: Money,
    actions: Vec<VirtualFillAllocation>,
    management_owner: PositionPin,
    opened_by_fill_ids: Vec<FillId>,
    /// Every broker fill already applied to this lot, with the facts it
    /// stated. Consulted before any economic field changes, so the same fill
    /// cannot be counted twice (`GPT-AUTO-CHECK-8c-0005` P0-2).
    fills: FillLedger,
    /// The cost basis of the fractions of a share capital actions left, awaiting the
    /// cash in lieu (module doc, "Capital actions"): still deployed money.
    in_lieu_pending: Money,
    /// Capital actions applied to the lot, oldest first.
    rebases: Vec<LotRebase>,
}

/// One capital action applied to a lot (module doc, "Capital actions").
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LotRebase {
    /// Ledger action id.
    pub action_id: String,
    /// Ledger revision last applied.
    pub revision: u32,
    /// The share factor in force.
    pub qty_factor: QtyFactor,
    /// Quantity and cost basis before the action (a correction starts over from them).
    pub qty_before: Qty,
    /// Cost basis before the action, the fraction's included.
    pub cost_before: Money,
    /// The fraction of a share left over, `fraction_rem / qty_factor.den()`.
    pub fraction_rem: i64,
    /// The cost basis that fraction carries (in [`PositionLot::in_lieu_pending`]).
    pub in_lieu_cost: Money,
}

/// What [`LotLedger::apply_corporate_action`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CorporateActionApplied {
    /// Applied to this many open lots.
    Applied {
        /// Open lots re-based.
        lots: usize,
    },
    /// This action at this revision was already applied: nothing moved.
    Replayed,
    /// A later revision of an applied action: re-based again from the lots it started
    /// from (or, the factor unchanged, only the revision recorded).
    Corrected {
        /// Open lots re-based.
        lots: usize,
    },
}

impl PositionLot {
    /// The cost basis of share fractions awaiting their cash in lieu (LIVE-12).
    pub const fn in_lieu_pending(&self) -> Money {
        self.in_lieu_pending
    }

    /// Capital actions applied to the lot, oldest first (LIVE-12).
    pub fn rebases(&self) -> &[LotRebase] {
        &self.rebases
    }

    /// `(qty, cost, fraction remainder, in-lieu cost)` of a lot holding `qty` at
    /// `cost` re-based by `factor`; the kept cost rounds down so it never grows.
    fn rebased(
        qty: Qty,
        cost: Money,
        factor: QtyFactor,
    ) -> Result<(Qty, Money, i64, Money), LotError> {
        let (kept, rem) = factor
            .shares(qty.raw())
            .map_err(|_| LotError::Overflow("corporate_action.shares"))?;
        let kept_cost = if rem == 0 {
            cost.raw()
        } else {
            let n = i128::from(cost.raw()) * i128::from(kept) * i128::from(factor.den());
            let d = i128::from(qty.raw()) * i128::from(factor.num());
            i64::try_from(n.div_euclid(d))
                .map_err(|_| LotError::Overflow("corporate_action.cost"))?
        };
        let in_lieu = cost
            .raw()
            .checked_sub(kept_cost)
            .ok_or(LotError::Overflow("corporate_action.in_lieu"))?;
        Ok((
            Qty::new(kept, 0)?,
            Money::new(kept_cost, cost.scale())?,
            rem,
            Money::new(in_lieu, cost.scale())?,
        ))
    }

    /// Re-bases this lot by `factor` from `qty_before`/`cost_before` (module doc).
    fn apply_rebase(
        &mut self,
        action_id: &str,
        revision: u32,
        factor: QtyFactor,
        qty_before: Qty,
        cost_before: Money,
    ) -> Result<(), LotError> {
        let (qty, cost, rem, in_lieu) = PositionLot::rebased(qty_before, cost_before, factor)?;
        if qty.raw() <= 0 {
            return Err(LotError::InvalidField {
                field: "corporate_action",
                reason: "the action leaves a lot no whole share",
            });
        }
        // A correction replaces the earlier in-lieu cost of the same action.
        let earlier = self
            .rebases
            .iter()
            .find(|r| r.action_id == action_id)
            .map(|r| r.in_lieu_cost);
        let mut pending = self.in_lieu_pending;
        if let Some(earlier) = earlier {
            pending = checked_sub("lot.in_lieu_pending", pending, earlier)?;
        }
        pending = checked_add("lot.in_lieu_pending", pending, in_lieu)?;
        self.qty = qty;
        self.cost_basis = cost;
        self.avg_cost = Price::new(ceil_div(cost.raw(), qty.raw()), cost.scale())?;
        self.in_lieu_pending = pending;
        let record = LotRebase {
            action_id: action_id.to_string(),
            revision,
            qty_factor: factor,
            qty_before,
            cost_before,
            fraction_rem: rem,
            in_lieu_cost: in_lieu,
        };
        match self.rebases.iter_mut().find(|r| r.action_id == action_id) {
            Some(existing) => *existing = record,
            None => self.rebases.push(record),
        }
        Ok(())
    }

    /// Economic book fixed by the opening allocation. Legacy rows remain unknown.
    pub fn economic_book(&self) -> Option<EconomicBook> {
        self.actions
            .first()
            .and_then(|a| a.provenance())
            .map(|p| p.book)
    }

    /// Every applied action, including its actor and intent/order/fill identities.
    /// Duplicate deliveries add no row. A late fill retains the order's actor.
    pub fn actions(&self) -> &[VirtualFillAllocation] {
        &self.actions
    }

    /// Sticky actual-path status, independent of who made the last exit.
    pub fn intervention_status(&self) -> InterventionStatus {
        if self.economic_book() != Some(EconomicBook::AutoLive) {
            InterventionStatus::NotApplicable
        } else if self.actions.iter().any(|a| {
            a.provenance()
                .is_some_and(|p| p.actor == ActionActor::Human)
        }) {
            InterventionStatus::HumanIntervened
        } else {
            InterventionStatus::Autonomous
        }
    }

    /// Realized P&L net of exit fees and the entry fees released with sold shares.
    /// On a full exit every cost/fee minor unit has been released exactly once.
    pub const fn realized_pnl(&self) -> Money {
        self.realized_pnl
    }

    fn check_action(&self, alloc: &VirtualFillAllocation) -> Result<(), LotError> {
        for previous in &self.actions {
            if previous.fill_id() == alloc.fill_id() && previous != alloc {
                return Err(LotError::ActionConflict);
            }
            if previous.order_id() == alloc.order_id()
                && (previous.intent_id() != alloc.intent_id()
                    || previous.provenance() != alloc.provenance()
                    || previous.side() != alloc.side())
            {
                return Err(LotError::ActionConflict);
            }
        }
        Ok(())
    }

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
            entry_fee_basis: alloc.allocated_fee(),
            realized_pnl: Money::new(0, price.scale())?,
            actions: vec![alloc.clone()],
            management_owner: alloc.pin().clone(),
            opened_by_fill_ids: vec![alloc.fill_id().clone()],
            fills,
            in_lieu_pending: Money::new(0, price.scale())?,
            rebases: Vec::new(),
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

    /// Every fee attributed to this lot, entry and exit, never folded into
    /// [`Self::avg_cost`].
    ///
    /// Reporting evidence. The part of it that settled exits is already inside
    /// [`Self::realized_pnl`], so an account that adds realized P&L to cash must
    /// not subtract this total as well — it uses [`Self::entry_fee_basis`].
    pub const fn accrued_fee(&self) -> Money {
        self.accrued_fee
    }

    /// Entry fee still attached to the shares this lot is still holding.
    ///
    /// Charged against cash when the shares were bought and not yet released:
    /// `reduce_lot` releases it share-for-share into realized P&L as the lot is
    /// sold down, and the final exit releases the exact residual. Zero once the
    /// lot is closed.
    pub const fn entry_fee_basis(&self) -> Money {
        self.entry_fee_basis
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

/// What [`LotLedger::restate_lot`] did (FIX-1025 A10).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LotRestated {
    /// The lot already held the broker's book: nothing moved.
    Unchanged,
    /// The lot's book is now the broker's; it held this before.
    Restated {
        /// Shares before.
        qty_before: Qty,
        /// Cost basis before.
        cost_before: Money,
    },
}

/// A strategy-only branch anchored immediately before the first human fill.
/// It uses the same lot arithmetic and pin as the actual path, but is never
/// included in net holdings, reconciliation or actual-account P&L.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AutonomousContinuation {
    fork_fill_id: FillId,
    lot: PositionLot,
    steps: Vec<AutonomousStep>,
}

/// Evidence for one terminal simulated order on the independent strategy path.
/// Partial fills belong to one outcome; OPEN outcomes must finish before filing.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AutonomousStep {
    intent: StrategyIntent,
    outcome: FillOutcome,
    versions: ModelVersions,
    evidence_refs: Vec<String>,
}

impl AutonomousContinuation {
    /// Actual fill whose human action caused the fork; not a simulated fill.
    pub const fn fork_fill_id(&self) -> &FillId {
        &self.fork_fill_id
    }

    /// Preserved inventory, basis, fees, pin and strategy-only realized outcome.
    pub const fn lot(&self) -> &PositionLot {
        &self.lot
    }

    /// Model results and original evidence; restart replays the same inputs.
    pub fn steps(&self) -> &[AutonomousStep] {
        &self.steps
    }
}

impl AutonomousStep {
    /// Autonomous intent, sized against the continuation's inventory.
    pub const fn intent(&self) -> &StrategyIntent {
        &self.intent
    }

    /// Exact per-fill prices/fees from the existing shadow model, never its MTM P&L.
    pub const fn outcome(&self) -> &FillOutcome {
        &self.outcome
    }

    /// Frozen fill/cost model versions.
    pub const fn versions(&self) -> &ModelVersions {
        &self.versions
    }

    /// References to the decision tape and simulation evidence.
    pub fn evidence_refs(&self) -> &[String] {
        &self.evidence_refs
    }
}

/// Comparable, fully realized outcomes. This is a report, never a ledger entry.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct InterventionComparison {
    /// Actual net realized P&L, already counted in the origin economic book.
    pub actual: Money,
    /// Independently continued strategy net outcome, excluded from actual P&L.
    pub autonomous: Money,
    /// `actual - autonomous`; positive means the intervention improved outcome.
    pub intervention_delta: Money,
}

/// The actual lots of one instrument, one account and one economic book.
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
    book: Option<EconomicBook>,
    autonomous: BTreeMap<LotId, AutonomousContinuation>,
}

impl LotLedger {
    /// Settled pure strategy outcome. Human-intervened lots require an independently
    /// settled continuation; manual/legacy books and still-open paths return None.
    pub fn strategy_realized_pnl(&self, lot_id: &LotId) -> Result<Option<Money>, LotError> {
        let actual = self
            .lot(lot_id)
            .ok_or_else(|| LotError::UnknownLot(lot_id.clone()))?;
        if self.book != Some(EconomicBook::AutoLive) {
            return Ok(None);
        }
        let strategy = match self.autonomous.get(lot_id) {
            Some(branch) if !branch.steps.is_empty() => &branch.lot,
            Some(_) => return Ok(None),
            None => actual,
        };
        Ok(strategy.is_closed().then_some(strategy.realized_pnl))
    }

    /// Strategy-only branch, absent until an AUTO_LIVE lot is human-intervened.
    pub fn autonomous_continuation(&self, lot_id: &LotId) -> Option<&AutonomousContinuation> {
        self.autonomous.get(lot_id)
    }

    /// Final comparison is unavailable while either path still holds inventory.
    /// Missing continuation evidence is never replaced by the human exit price.
    pub fn intervention_comparison(
        &self,
        lot_id: &LotId,
    ) -> Result<Option<InterventionComparison>, LotError> {
        let actual = self
            .lot(lot_id)
            .ok_or_else(|| LotError::UnknownLot(lot_id.clone()))?;
        let Some(continuation) = self.autonomous.get(lot_id) else {
            return Ok(None);
        };
        if !actual.is_closed() || !continuation.lot.is_closed() || continuation.steps.is_empty() {
            return Ok(None);
        }
        let scale = actual
            .realized_pnl
            .scale()
            .max(continuation.lot.realized_pnl.scale());
        let actual = actual.realized_pnl.normalize_to(scale)?;
        let autonomous = continuation.lot.realized_pnl.normalize_to(scale)?;
        Ok(Some(InterventionComparison {
            actual,
            autonomous,
            intervention_delta: checked_sub("intervention.delta", actual, autonomous)?,
        }))
    }

    /// Continues the preserved strategy path with a terminal realistic shadow
    /// outcome. Callers run the pinned strategy against this branch's inventory
    /// and its original decision tape, not against the human-modified actual lot.
    /// No actual AUTO action is copied implicitly after the fork: even its size
    /// may depend on the human intervention. Pending/late orders likewise need
    /// their independent continuation on the same tape.
    ///
    /// Exact order replays are no-ops; changed evidence under the same intent id
    /// is a conflict. Every fill passes through existing netting, allocation and
    /// lot reducers. A failed multi-fill outcome changes neither branch. Restore
    /// actual allocations through `FillAllocator` and replay delivery order, then
    /// replay these steps (re-derive outcomes from the recorded shadow tape).
    pub fn continue_autonomous(
        &mut self,
        intent: &StrategyIntent,
        outcome: &FillOutcome,
        versions: &ModelVersions,
        evidence_refs: &[String],
    ) -> Result<LotApplied, LotError> {
        use crate::fill_model::Remainder;

        let provenance = intent.provenance().ok_or(LotError::BookMismatch)?;
        if self.book != Some(EconomicBook::AutoLive)
            || provenance.book != EconomicBook::AutoLive
            || provenance.actor != ActionActor::Auto
            || intent.instrument_id() != &self.instrument_id
        {
            return Err(LotError::Counterfactual(
                "requires an AUTO intent in the originating book",
            ));
        }
        let lot_id = intent.lot_id().ok_or(LotError::MissingLotId)?;
        let branch = self
            .autonomous
            .get(lot_id)
            .ok_or(LotError::Counterfactual("no human-intervention anchor"))?;
        if branch.lot.management_owner != *intent.pin() {
            return Err(LotError::Counterfactual("origin pin must remain unchanged"));
        }
        if outcome.arm() != Arm::Realistic
            || matches!(outcome.remainder(), Remainder::Open)
            || outcome.filled().raw() > intent.qty().raw()
            || (outcome.remainder() == Remainder::Filled && outcome.filled() != intent.qty())
            || evidence_refs.is_empty()
            || evidence_refs
                .iter()
                .any(|reference| reference.trim().is_empty())
        {
            return Err(LotError::Counterfactual(
                "requires terminal realistic fills and nonblank evidence",
            ));
        }
        let step = AutonomousStep {
            intent: intent.clone(),
            outcome: outcome.clone(),
            versions: versions.clone(),
            evidence_refs: evidence_refs.to_vec(),
        };
        if let Some(previous) = branch
            .steps
            .iter()
            .find(|s| s.intent.intent_id() == intent.intent_id())
        {
            return if previous == &step {
                Ok(LotApplied::Replayed)
            } else {
                Err(LotError::Counterfactual("conflicting continuation intent"))
            };
        }
        if let Some(previous) = branch.steps.last()
            && (previous.versions != *versions || previous.intent.ordering() >= intent.ordering())
        {
            return Err(LotError::Counterfactual(
                "model versions or causal order changed",
            ));
        }
        // Synthetic identities live only in this isolated branch. Length-prefixed
        // intent plus fill index is injective; no wall clock or random id enters.
        let id = format!(
            "cf:{}:{}",
            intent.intent_id().as_str().len(),
            intent.intent_id()
        );
        let order_id = OrderId::new(&id).map_err(|e| LotError::Execution(e.to_string()))?;
        let netted = net_intents(
            intent.account(),
            intent.instrument_id(),
            std::slice::from_ref(intent),
        )
        .map_err(|e| LotError::Execution(e.to_string()))?;
        let mut allocator = FillAllocator::new(netted.executed_allocation(), order_id.clone())
            .map_err(|e| LotError::Execution(e.to_string()))?;
        let mut isolated = LotLedger::for_book(self.instrument_id.clone(), EconomicBook::AutoLive);
        isolated.lots.push(branch.lot.clone());
        // Shadow fee models can carry finer precision than exchange prices.
        // Widen the isolated balance exactly; never round fees or actual cash.
        let scale = outcome
            .fills()
            .iter()
            .fold(branch.lot.avg_cost.scale(), |scale, fill| {
                scale.max(fill.price().scale()).max(fill.fee().scale())
            });
        let balance = &mut isolated.lots[0];
        balance.avg_cost = balance.avg_cost.normalize_to(scale)?;
        balance.cost_basis = balance.cost_basis.normalize_to(scale)?;
        balance.accrued_fee = balance.accrued_fee.normalize_to(scale)?;
        balance.entry_fee_basis = balance.entry_fee_basis.normalize_to(scale)?;
        balance.realized_pnl = balance.realized_pnl.normalize_to(scale)?;
        for (index, fill) in outcome.fills().iter().enumerate() {
            if index > 0 && outcome.fills()[index - 1].at_ns() > fill.at_ns() {
                return Err(LotError::Counterfactual("fills must preserve tape order"));
            }
            let fill_id = FillId::new(format!("{id}:{index}"))
                .map_err(|e| LotError::Execution(e.to_string()))?;
            let price = fill.price().normalize_to(scale)?;
            if let Some(limit) = intent.limit() {
                let common = scale.max(limit.scale());
                let price_raw = price.normalize_to(common)?.raw();
                let limit_raw = limit.normalize_to(common)?.raw();
                if match intent.side() {
                    Side::Buy => price_raw > limit_raw,
                    Side::Sell => price_raw < limit_raw,
                } {
                    return Err(LotError::Counterfactual(
                        "fill violates the autonomous intent limit",
                    ));
                }
            }
            let rows = allocator
                .allocate(
                    &BrokerFill {
                        fill_id,
                        order_id: order_id.clone(),
                        side: intent.side(),
                        qty: fill.qty(),
                        price,
                        fee: fill.fee().normalize_to(scale)?,
                    },
                    None,
                    AllocationRule::ProRata,
                )
                .map_err(|e| LotError::Execution(e.to_string()))?;
            for row in &rows {
                match row.side() {
                    Side::Buy => isolated.open_lot(row, price)?,
                    Side::Sell => isolated.reduce_lot(row, price)?,
                };
            }
        }
        let mut completed = branch.clone();
        completed.lot = isolated.lots.remove(0);
        completed.steps.push(step);
        self.autonomous.insert(lot_id.clone(), completed);
        Ok(LotApplied::Applied)
    }

    /// One instrument in exactly one economic book. No action can change this.
    pub fn for_book(instrument_id: InstrumentId, book: EconomicBook) -> Self {
        Self {
            book: Some(book),
            ..Self::new(instrument_id)
        }
    }

    /// Economic book, or explicitly unclassified for the legacy constructor.
    pub const fn economic_book(&self) -> Option<EconomicBook> {
        self.book
    }

    /// Actual realized P&L for this book only. Counterfactuals never participate.
    /// An empty book has no money grid yet; legacy/unknown ownership is refused.
    pub fn actual_realized_pnl(&self) -> Result<Option<Money>, LotError> {
        if self.book.is_none() {
            return Err(LotError::BookMismatch);
        }
        self.lots.iter().try_fold(None, |total, lot| {
            Ok(Some(match total {
                None => lot.realized_pnl,
                Some(total) => checked_add("ledger.realized_pnl", total, lot.realized_pnl)?,
            }))
        })
    }

    fn check_book(&self, alloc: &VirtualFillAllocation) -> Result<(), LotError> {
        if self.book != alloc.provenance().map(|p| p.book) {
            return Err(LotError::BookMismatch);
        }
        Ok(())
    }

    fn fork_before(&mut self, index: usize, alloc: &VirtualFillAllocation) {
        if alloc
            .provenance()
            .is_some_and(|p| p.book == EconomicBook::AutoLive && p.actor == ActionActor::Human)
        {
            let lot = &self.lots[index];
            self.autonomous
                .entry(lot.lot_id.clone())
                .or_insert_with(|| AutonomousContinuation {
                    fork_fill_id: alloc.fill_id().clone(),
                    lot: lot.clone(),
                    steps: Vec::new(),
                });
        }
    }

    /// An unclassified legacy ledger for one instrument. It cannot consume an
    /// explicitly attributed book or report economic performance. New callers
    /// use `for_book`; an actor/book is never guessed for old tapes.
    pub fn new(instrument_id: InstrumentId) -> LotLedger {
        LotLedger {
            instrument_id,
            lots: Vec::new(),
            book: None,
            autonomous: BTreeMap::new(),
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
        self.check_book(alloc)?;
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
            if alloc.provenance().is_some_and(|p| match p.book {
                EconomicBook::AutoLive => p.actor != ActionActor::Auto,
                EconomicBook::ManualLive | EconomicBook::ManualToss => {
                    p.actor != ActionActor::Human
                }
                EconomicBook::Shadow => false,
            }) {
                return Err(LotError::OriginActorMismatch);
            }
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
            FillVerdict::ExactDuplicate => {
                existing.check_action(alloc)?;
                return Ok(LotApplied::Replayed);
            }
            FillVerdict::Conflict { differs, .. } => {
                return Err(LotError::FillConflict {
                    lot_id,
                    fill_id: alloc.fill_id().to_string(),
                    differs,
                });
            }
            FillVerdict::New => {}
        }
        existing.check_action(alloc)?;
        if existing.is_closed()
            && !existing.actions.iter().any(|previous| {
                previous.order_id() == alloc.order_id() && previous.side() == Side::Buy
            })
        {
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

        let new_entry_fee = checked_add(
            "lot.entry_fee_basis",
            existing.entry_fee_basis,
            alloc.allocated_fee(),
        )?;
        self.fork_before(index, alloc);
        let lot = &mut self.lots[index];
        lot.qty = new_qty;
        lot.cost_basis = new_cost;
        lot.avg_cost = new_avg;
        lot.entry_fee_basis = new_entry_fee;
        lot.actions.push(alloc.clone());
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
        self.check_book(alloc)?;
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
            FillVerdict::ExactDuplicate => {
                existing.check_action(alloc)?;
                return Ok(LotApplied::Replayed);
            }
            FillVerdict::Conflict { differs, .. } => {
                return Err(LotError::FillConflict {
                    lot_id,
                    fill_id: alloc.fill_id().to_string(),
                    differs,
                });
            }
            FillVerdict::New => {}
        }
        existing.check_action(alloc)?;
        if qty.raw() > existing.qty.raw() {
            return Err(LotError::ReduceExceedsLot {
                lot_id,
                held: existing.qty.raw(),
                requested: qty.raw(),
            });
        }

        // Keep the existing conservative average-cost rule, but release the exact
        // residual on the final exit: rounded display averages cannot create P&L.
        let new_qty = Qty::new(existing.qty.raw() - qty.raw(), 0)?;
        let removed_cost = if new_qty.raw() == 0 {
            existing.cost_basis
        } else {
            let raw = (i128::from(qty.raw()) * i128::from(existing.avg_cost.raw()))
                .min(i128::from(existing.cost_basis.raw()));
            Money::new(
                i64::try_from(raw).map_err(|_| LotError::Overflow("reduce.cost"))?,
                price.scale(),
            )?
        };
        let entry_fee = Money::new(
            i64::try_from(
                i128::from(existing.entry_fee_basis.raw()) * i128::from(qty.raw())
                    / i128::from(existing.qty.raw()),
            )
            .map_err(|_| LotError::Overflow("reduce.entry_fee"))?,
            price.scale(),
        )?;
        let proceeds = mul_qty_price("reduce.proceeds", qty, price)?;
        let pnl = checked_sub("reduce.pnl", proceeds, removed_cost)?;
        let pnl = checked_sub("reduce.pnl", pnl, entry_fee)?;
        let pnl = checked_sub("reduce.pnl", pnl, alloc.allocated_fee())?;
        let new_realized = checked_add("lot.realized_pnl", existing.realized_pnl, pnl)?;
        let new_cost = checked_sub("lot.cost_basis", existing.cost_basis, removed_cost)?;
        let new_entry_fee =
            checked_sub("lot.entry_fee_basis", existing.entry_fee_basis, entry_fee)?;
        let new_fee = checked_add(
            "lot.accrued_fee",
            existing.accrued_fee,
            alloc.allocated_fee(),
        )?;

        self.fork_before(index, alloc);
        let lot = &mut self.lots[index];
        lot.qty = new_qty;
        lot.cost_basis = new_cost;
        lot.entry_fee_basis = new_entry_fee;
        lot.accrued_fee = new_fee;
        lot.realized_pnl = new_realized;
        lot.actions.push(alloc.clone());
        lot.fills
            .record(alloc.fill_id().clone(), facts)
            .map_err(|_| LotError::InvalidField {
                field: "lot.fills",
                reason: "the lot ledger refused a fill it had just judged new",
            })?;
        Ok(LotApplied::Applied)
    }

    /// Re-bases every open lot (and every open autonomous continuation) by one capital
    /// action's share factor (module doc, "Capital actions"; `plan/LIVE.md` LIVE-12).
    ///
    /// The same action at the same revision is [`CorporateActionApplied::Replayed`]; a
    /// later revision re-bases again from the quantities and costs the lots had before
    /// the action ([`CorporateActionApplied::Corrected`]); an earlier one is refused.
    /// Refused with nothing moved: a factor that leaves a share the lots cannot attribute
    /// ([`LotError::CorporateActionLeftover`], with the broker's expected count), or a lot
    /// with no whole share left. The caller applies it only with no order live (an order
    /// would straddle the ex-date — the position reducer refuses the same).
    pub fn apply_corporate_action(
        &mut self,
        action_id: &str,
        revision: u32,
        factor: QtyFactor,
    ) -> Result<CorporateActionApplied, LotError> {
        if action_id.trim().is_empty() {
            return Err(LotError::BlankField("corporate_action.action_id"));
        }
        let open: Vec<usize> = (0..self.lots.len())
            .filter(|&i| self.lots[i].qty.raw() > 0)
            .collect();
        let applied = open
            .iter()
            .filter_map(|&i| {
                self.lots[i]
                    .rebases
                    .iter()
                    .find(|r| r.action_id == action_id)
            })
            .cloned()
            .collect::<Vec<_>>();
        let correction = !applied.is_empty();
        if correction {
            if applied.len() != open.len() {
                return Err(LotError::InvalidField {
                    field: "corporate_action",
                    reason: "the action reached only some of the open lots",
                });
            }
            let held = applied[0].revision;
            if applied
                .iter()
                .all(|r| r.revision == revision && r.qty_factor == factor)
            {
                return Ok(CorporateActionApplied::Replayed);
            }
            if revision <= held {
                return Err(LotError::InvalidField {
                    field: "corporate_action.revision",
                    reason: "an older or conflicting revision of an applied action",
                });
            }
        }
        // The lots' starting points: before the action (a correction starts over).
        let starts: Vec<(usize, Qty, Money)> = open
            .iter()
            .map(|&i| {
                let lot = &self.lots[i];
                match lot.rebases.iter().find(|r| r.action_id == action_id) {
                    Some(r) => (i, r.qty_before, r.cost_before),
                    None => (i, lot.qty, lot.cost_basis),
                }
            })
            .collect();
        // Account-level rounding (the broker's) must equal the lots' (module doc).
        let mut held_before: i64 = 0;
        let mut kept: i64 = 0;
        for (_, qty, _) in &starts {
            held_before = held_before
                .checked_add(qty.raw())
                .ok_or(LotError::Overflow("corporate_action.held"))?;
            let (k, _) = factor
                .shares(qty.raw())
                .map_err(|_| LotError::Overflow("corporate_action.shares"))?;
            kept = kept
                .checked_add(k)
                .ok_or(LotError::Overflow("corporate_action.kept"))?;
        }
        let (broker_expected, _) = factor
            .shares(held_before)
            .map_err(|_| LotError::Overflow("corporate_action.shares"))?;
        if kept != broker_expected {
            return Err(LotError::CorporateActionLeftover {
                action_id: action_id.to_string(),
                lots_kept: kept,
                broker_expected,
            });
        }
        // Everything is checked on copies first: a refusal moves nothing.
        let mut next = self.lots.clone();
        for (i, qty, cost) in &starts {
            next[*i].apply_rebase(action_id, revision, factor, *qty, *cost)?;
        }
        let mut autonomous = self.autonomous.clone();
        for branch in autonomous.values_mut() {
            if branch.lot.qty.raw() > 0 {
                let (qty, cost) = match branch.lot.rebases.iter().find(|r| r.action_id == action_id)
                {
                    Some(r) => (r.qty_before, r.cost_before),
                    None => (branch.lot.qty, branch.lot.cost_basis),
                };
                branch
                    .lot
                    .apply_rebase(action_id, revision, factor, qty, cost)?;
            }
        }
        self.lots = next;
        self.autonomous = autonomous;
        let lots = starts.len();
        Ok(if correction {
            CorporateActionApplied::Corrected { lots }
        } else {
            CorporateActionApplied::Applied { lots }
        })
    }

    /// Sets one open lot's book to the broker's holding of its pair (FIX-1025 A10, 정민님
    /// 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"): `qty` shares at `cost_basis`, the
    /// average `ceil(cost / qty)` as a fill's. Its fills, its actions, its pin, its fee basis,
    /// its realized P&L and its capital actions stay; the caller writes the cost's change into
    /// the account's restatement term (`restated_raw`), so the restated book moves no cash.
    /// `qty` zero closes the lot: its cost goes, and the entry fee still attached to it is
    /// released into its realized P&L (the fee was paid; no share is left to carry it). The
    /// same book is [`LotRestated::Unchanged`].
    ///
    /// Refused, nothing moved: an unknown or closed lot, a fractional or negative `qty`, a
    /// cost off the lot's money scale, a negative cost, or a cost that is not zero exactly when
    /// `qty` is.
    pub fn restate_lot(
        &mut self,
        lot_id: &LotId,
        qty: Qty,
        cost_basis: Money,
    ) -> Result<LotRestated, LotError> {
        let Some(index) = self.lots.iter().position(|lot| lot.lot_id == *lot_id) else {
            return Err(LotError::UnknownLot(lot_id.clone()));
        };
        let lot = &self.lots[index];
        if lot.qty.raw() == 0 {
            return Err(LotError::InvalidField {
                field: "restate.lot",
                reason: "a closed lot has no book to restate",
            });
        }
        if qty.scale() != 0 || qty.raw() < 0 {
            return Err(LotError::InvalidField {
                field: "restate.qty",
                reason: "must be whole, non-negative shares",
            });
        }
        if cost_basis.scale() != lot.cost_basis.scale() {
            return Err(LotError::ScaleMismatch("restate.cost_basis"));
        }
        if cost_basis.raw() < 0 || (qty.raw() == 0) != (cost_basis.raw() == 0) {
            return Err(LotError::InvalidField {
                field: "restate.cost_basis",
                reason: "must be positive for shares held and zero for none",
            });
        }
        if qty == lot.qty && cost_basis == lot.cost_basis {
            return Ok(LotRestated::Unchanged);
        }
        let (avg, entry_fee, realized) = if qty.raw() == 0 {
            (
                lot.avg_cost,
                Money::new(0, lot.entry_fee_basis.scale())?,
                checked_sub("restate.realized", lot.realized_pnl, lot.entry_fee_basis)?,
            )
        } else {
            (
                Price::new(ceil_div(cost_basis.raw(), qty.raw()), cost_basis.scale())?,
                lot.entry_fee_basis,
                lot.realized_pnl,
            )
        };
        let before = (lot.qty, lot.cost_basis);
        let lot = &mut self.lots[index];
        lot.qty = qty;
        lot.cost_basis = cost_basis;
        lot.avg_cost = avg;
        lot.entry_fee_basis = entry_fee;
        lot.realized_pnl = realized;
        Ok(LotRestated::Restated {
            qty_before: before.0,
            cost_before: before.1,
        })
    }

    /// Moves one fill's fee on one lot by `delta` (FIX-1025 A10: the fill's share, by notional,
    /// of the broker's fees and tax of its day, less what the lot carries for it now). A buy's
    /// fee on a lot still holding shares moves its entry fee basis — never below zero, the rest
    /// realized; a sell's, or a buy's on a closed lot, moves its realized P&L. The lot's total
    /// of fees moves by `delta` either way. Refused, nothing moved: an unknown lot, a fill the
    /// lot never applied, a delta off the lot's money scale, or a total of fees it would take
    /// below zero.
    pub fn restate_fee(
        &mut self,
        lot_id: &LotId,
        fill_id: &FillId,
        delta: Money,
    ) -> Result<(), LotError> {
        let Some(index) = self.lots.iter().position(|lot| lot.lot_id == *lot_id) else {
            return Err(LotError::UnknownLot(lot_id.clone()));
        };
        let lot = &self.lots[index];
        let Some(side) = lot
            .actions
            .iter()
            .find(|action| action.fill_id() == fill_id)
            .map(VirtualFillAllocation::side)
        else {
            return Err(LotError::InvalidField {
                field: "restate.fill_id",
                reason: "the lot never applied this fill",
            });
        };
        if delta.scale() != lot.accrued_fee.scale() {
            return Err(LotError::ScaleMismatch("restate.fee"));
        }
        let accrued = checked_add("restate.accrued_fee", lot.accrued_fee, delta)?;
        if accrued.raw() < 0 {
            return Err(LotError::InvalidField {
                field: "restate.fee",
                reason: "the lot's fees would fall below zero",
            });
        }
        let (basis, realized) = if side == Side::Buy && lot.qty.raw() > 0 {
            let moved = checked_add("restate.entry_fee_basis", lot.entry_fee_basis, delta)?;
            if moved.raw() >= 0 {
                (moved, lot.realized_pnl)
            } else {
                // Less fee than the basis still carries: the basis empties, and what it
                // released before is given back to the realized P&L.
                (
                    Money::new(0, moved.scale())?,
                    checked_sub("restate.realized", lot.realized_pnl, moved)?,
                )
            }
        } else {
            (
                lot.entry_fee_basis,
                checked_sub("restate.realized", lot.realized_pnl, delta)?,
            )
        };
        let lot = &mut self.lots[index];
        lot.accrued_fee = accrued;
        lot.entry_fee_basis = basis;
        lot.realized_pnl = realized;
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

    /// Compares this book's actual lots against the caller's book-attributed
    /// broker quantity without touching either. Do not supply an account-wide
    /// net containing other economic books; reconciliation must retain ownership.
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
    if alloc.side() != side {
        return Err(LotError::InvalidField {
            field: "allocation.side",
            reason: "must match the executed side",
        });
    }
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

fn checked_sub(field: &'static str, a: Money, b: Money) -> Result<Money, LotError> {
    if a.scale() != b.scale() {
        return Err(LotError::ScaleMismatch(field));
    }
    let raw = a
        .raw()
        .checked_sub(b.raw())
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
        num / den + i64::from(num % den != 0)
    } else {
        num / den
    }
}

// ── errors ───────────────────────────────────────────────────────────────────

/// Every way the lot ledger refuses. A refusal never mutates the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LotError {
    /// The allocation names a different book, or leaves a required book unknown.
    #[error("economic book mismatch or unstated ownership")]
    BookMismatch,

    /// Opening actor does not match the declared origin book.
    #[error("opening actor contradicts the origin book")]
    OriginActorMismatch,

    /// An already known fill/action changed actor or attribution.
    #[error("action provenance conflicts with the recorded order/fill")]
    ActionConflict,

    /// A counterfactual continuation lacks its anchor or has contradictory evidence.
    #[error("invalid autonomous continuation: {0}")]
    Counterfactual(&'static str),

    /// Netting or allocation refused a counterfactual fill.
    #[error("counterfactual execution: {0}")]
    Execution(String),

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

    /// A closed lot cannot take a new buy order; open a new lot id.
    /// Late fills on a buy order already attributed to this lot remain receipts,
    /// not a new entry authorization, and are applied exactly once.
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

    /// A capital action would leave shares the lots cannot attribute: per-lot rounding
    /// keeps `lots_kept`, the broker's account-level rounding `broker_expected`
    /// (LIVE-12). Nothing moved; the caller reconciles and blocks adds.
    #[error(
        "corporate action {action_id}: the lots keep {lots_kept} shares, the broker {broker_expected}          ({} share(s) no lot can own)",
        .broker_expected - .lots_kept
    )]
    CorporateActionLeftover {
        /// Ledger action id.
        action_id: String,
        /// Σ whole shares the lots keep.
        lots_kept: i64,
        /// Whole shares the broker's account-level rounding keeps.
        broker_expected: i64,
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
