//! What the reducer consumes.
//!
//! Every variant carries a [`OrderingKey`]. The reducer refuses a key that is
//! not strictly after the last one applied, which makes a duplicate delivery
//! and a replayed-out-of-order delivery the same, harmless thing: the state
//! comes back unchanged ([`crate::PositionError::NonMonotonicEvent`]).
//!
//! Fills and cancels are attributed by [`OrderId`] and deduplicated by
//! [`FillId`]. `STRATEGY.md` §14 is explicit that rung attribution is "잔고
//! 차분이 아니라 order_id 로만", so no variant here offers a balance
//! difference as an alternative.
//!
//! Wall-clock time enters only through [`PositionEvent::Clock`]. There is no
//! `SystemTime::now()` anywhere in this crate, which is what lets the
//! `PM_PROTECTION` deadline golden be a fixture instead of a `sleep`.

use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::time::OrderingKey;

use crate::intent::{Purpose, Side};
use crate::state::{FillId, OrderId, RungId, Sleeve};

code_enum! {
    /// Why an exit was asked for.
    ///
    /// `Protective` is the one that survives a kill (`STRATEGY.md` §8:
    /// "청산·보호 SELL 은 kill 게이트 밖").
    pub enum ExitReason {
        /// Stop, kill flatten, VI, data protection — risk reduction.
        Protective => "PROTECTIVE",
        /// Take-profit or planned target.
        TakeProfit => "TAKE_PROFIT",
        /// Thesis invalidated; leave the position.
        ThesisInvalidated => "THESIS_INVALIDATED",
        /// Holding limit / time stop reached.
        TimeLimit => "TIME_LIMIT",
    }
}

/// How execution resolved one order during reconciliation.
///
/// This is the attribution a net position snapshot cannot supply. Without at
/// least one of these the reducer keeps the capital recovery-locked
/// (GPT-AUTO-CHECK-8c-0002 P0-3).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ReconciledOrder {
    /// Order the allocation belongs to.
    pub order_id: OrderId,
    /// Shares the broker says this order filled.
    pub cumulative_filled: Qty,
    /// Shares the broker says are still working.
    pub remaining: Qty,
    /// Shares the broker says were cancelled.
    pub cancelled: Qty,
    /// The fills that make up `cumulative_filled`, when execution knows them.
    ///
    /// The same axis `stock_execution`'s `ReconcileResolved` carries and for
    /// the same reason: a cumulative quantity says *how many* shares are
    /// accounted for and nothing about *which*. It is read **literally** — a
    /// fill on this list is inside the figure beside it, a fill that is not is
    /// outside it — which is what decides a fill held in
    /// [`crate::PositionState::pending_fills`]: a listed one is the name of
    /// shares already counted and is promoted without moving a share, an
    /// unlisted one keeps waiting, and `None` is a broker that carried no
    /// identity at all and therefore names nothing. Reading the absence as
    /// "new quantity" instead is the inversion `GPT-AUTO-CHECK-8c-0009` P0-1
    /// removed; the one refusal left is a list that names more shares than the
    /// order ever counted without a name.
    pub counted_fill_ids: Option<Vec<FillId>>,
    /// `true` when the figures are the lot's own record, listed only so the
    /// allocation covers every live order — the broker did not answer for
    /// this order. An SB-50 unknown buy leaves the unknown set only on an
    /// answer (`false`): a restatement of its last figures says nothing about
    /// fills the lost answer may have hidden (lead 46 review of eb88bf1ff).
    /// Not on the wire when `false`, so the bytes of every answer stay as
    /// they were.
    #[serde(skip_serializing_if = "is_false")]
    pub restated: bool,
}

/// `serde` skip predicate of [`ReconciledOrder::restated`].
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// What the broker says we hold, used to leave
/// [`crate::PositionPhase::UnknownRecovery`].
///
/// `qty` and `avg_price` are the net snapshot. `orders` is the per-order
/// allocation; when it is empty the snapshot is **observation only** and may
/// not settle any reservation.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct BrokerTruth {
    /// Shares the broker reports.
    pub qty: Qty,
    /// Cost basis the broker reports.
    pub avg_price: Price,
    /// Per-order allocation from execution reconciliation. Empty = net
    /// snapshot only.
    pub orders: Vec<ReconciledOrder>,
}

impl BrokerTruth {
    /// A net snapshot with no per-order allocation.
    pub fn net_only(qty: Qty, avg_price: Price) -> BrokerTruth {
        BrokerTruth {
            qty,
            avg_price,
            orders: Vec::new(),
        }
    }

    /// Whether this truth carries any per-order allocation at all.
    ///
    /// Necessary but **not** sufficient to settle a reservation: the reducer
    /// additionally requires the allocation to name every order that is still
    /// live, and to name each of them once. A truth that accounts for one of
    /// two live rungs is an allocation for that rung, not a settlement of the
    /// position's capital (GPT-AUTO-CHECK-8c-0003 P0-1).
    pub fn is_attributed(&self) -> bool {
        !self.orders.is_empty()
    }
}

/// What an absorption add answers ([`PositionEvent::AbsorbAddRequested`], FLOW-1018 §1-5): the
/// reduce filing the lot trimmed a third on, the sell order of that trim — the reducer reads the
/// shares it sold on today's basis (the most the add buys back, never more than the lot held
/// before the filing) and that it is done — and the absorption reclaim's floor, the stop's lowest
/// place when the add is asked.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AbsorbGrant {
    /// The filing (its receipt or accession number).
    pub filing: String,
    /// The trim of `filing`: this lot's sell order.
    pub trim: OrderId,
    /// The reclaim's floor: the F4 setup's invalidation less the cushion, on the tick grid.
    pub floor: Price,
}

/// Everything that can move a position.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum PositionEvent {
    /// An order finished filling.
    ///
    /// Both the broker order and the side are **stated**, never inferred. An
    /// earlier shape carried `Option<OrderId>` and read its absence as "this
    /// is a sell", which threw away the identity of every reduce order: a new
    /// `fill_id` with a plausible quantity and price was enough to shrink the
    /// book, and two sells of the same id under different broker orders
    /// compared as the same statement (`GPT-AUTO-CHECK-0010` P0, IN-0024).
    Fill {
        /// Causal order.
        ordering: OrderingKey,
        /// Broker fill id; a repeat is refused, not re-applied.
        fill_id: FillId,
        /// Broker order this fill belongs to — a planned rung's order or the
        /// lot's [`crate::EntryOrder`] for a buy, a registered
        /// [`crate::ExitOrder`] for a sell.
        order_id: OrderId,
        /// Side as executed, from the order that produced it.
        side: Side,
        /// Shares filled by this event.
        qty: Qty,
        /// Fill price.
        price: Price,
    },
    /// An order filled partially and is still working.
    PartialFill {
        /// Causal order.
        ordering: OrderingKey,
        /// Broker fill id.
        fill_id: FillId,
        /// Broker order this fill belongs to.
        order_id: OrderId,
        /// Side as executed.
        side: Side,
        /// Shares filled by this event.
        filled_qty: Qty,
        /// Shares still working after it. Checked against the order's own
        /// remainder rather than trusted (`filled + remaining == remaining
        /// before`).
        remaining_qty: Qty,
        /// Fill price.
        price: Price,
    },
    /// A reduce order was sent to the broker and now has an identity.
    ///
    /// The SELL-side counterpart of [`PositionEvent::AddRequested`]: an
    /// [`PositionEvent::ExitRequested`] (or a policy's take-profit) produces a
    /// [`crate::PositionIntent::OrderIntent`], the runtime submits it, and
    /// this event tells the book which broker order that became. Only a
    /// registered order may reduce the position, and registering one puts the
    /// lot in the phase it works under: an `EXIT` or `PROTECTIVE_EXIT` makes it
    /// `EXITING`, a `REDUCE` raises an `OPEN` lot to `REDUCING`.
    ExitOrderSubmitted {
        /// Causal order.
        ordering: OrderingKey,
        /// Idempotent broker order id the runtime assigned
        /// (`IMP-CODE-RULES` §7: stable across a restart).
        order_id: OrderId,
        /// Shares the order was sent for; the ceiling its fills may not pass.
        qty: Qty,
        /// What the order is for. An `ADD` is refused — a buy has a rung.
        purpose: Purpose,
    },
    /// The broker confirmed it will not work part or all of a registered
    /// reduce order any further.
    ///
    /// Registration is a promise against the position: `Σ outstanding` may
    /// never pass the shares held, so an order that is cancelled and says so
    /// nowhere keeps promising shares no broker is working, and every later
    /// exit is refused for the rest of the lot's life (`GPT-AUTO-CHECK-0010`
    /// 잔여, `plan/S8.md` D ④-c). This is the event that says so.
    ///
    /// It is the SELL-side counterpart of `stock_execution`'s
    /// `observed_cancelled` and carries the same kind of number — the broker's
    /// **cumulative** confirmed cancellation on that order, not an increment —
    /// so a redelivered answer resolves the same shares rather than twice as
    /// many. The order row stays in the registry when it resolves: a fill
    /// arriving afterwards is then refused by the order's own conservation
    /// equation instead of becoming an unattributable sell.
    ExitOrderCancelled {
        /// Causal order.
        ordering: OrderingKey,
        /// Registered reduce order the broker cancelled on. An order this
        /// position never registered is refused.
        order_id: OrderId,
        /// Cumulative shares the broker confirms will never fill on it.
        /// `filled + cancelled` may not pass the order's size.
        cancelled_qty: Qty,
    },
    /// The broker acknowledged a cancel. Only now may the unfilled remainder
    /// be released, and only this order's remainder. An acknowledgement that
    /// leaves a lot holding nothing, with no buy still live, closes it.
    ///
    /// It answers a [`PositionEvent::CancelRequested`] and therefore resolves
    /// [`crate::RungStatus::CancelPending`] and nothing else. A cancellation
    /// the broker originated by itself was never requested, so it is not this
    /// event: it arrives as broker truth through [`PositionEvent::LostAck`] and
    /// an attributed [`PositionEvent::Reconciled`]
    /// (GPT-AUTO-CHECK-8c-0003 P1).
    CancelAck {
        /// Causal order.
        ordering: OrderingKey,
        /// Order that was cancelled.
        order_id: OrderId,
        /// Unfilled quantity the broker returned.
        released_qty: Qty,
    },
    /// The broker refused the cancel and confirmed the order is still working.
    CancelRejected {
        /// Causal order.
        ordering: OrderingKey,
        /// Order whose cancel was refused.
        order_id: OrderId,
    },
    /// The acknowledgement was lost: broker truth is unknown.
    LostAck {
        /// Causal order.
        ordering: OrderingKey,
        /// Order involved, when it is known.
        order_id: Option<OrderId>,
    },
    /// Reconciliation finished. Only an attributed truth settles capital.
    Reconciled {
        /// Causal order.
        ordering: OrderingKey,
        /// Authoritative broker position, with or without allocation.
        broker_truth: BrokerTruth,
    },
    /// Someone asked to move the stop. A lower price is refused.
    StopUpdateRequested {
        /// Causal order.
        ordering: OrderingKey,
        /// Proposed stop.
        new_stop: Price,
    },
    /// Someone asked to take a planned rung, by its index in the frozen plan.
    /// New risk, so refused under a kill and while a full exit is in force.
    AddRequested {
        /// Causal order.
        ordering: OrderingKey,
        /// Index into [`crate::PlannedLadder::rungs`].
        tranche_idx: usize,
        /// Idempotent order id the runtime assigns to the resulting order
        /// (`IMP-CODE-RULES` §7: stable across a restart).
        order_id: OrderId,
        /// A ceiling on the shares the order may take — a leg short of cash
        /// sends what the cash pays (`plan/impl/STR-31-setups.md` v1.15-b
        /// rule 3). `None` = the reducer's own size; it only ever lowers it.
        #[serde(skip_serializing_if = "Option::is_none")]
        max_qty: Option<Qty>,
    },
    /// Someone asked to add to a winner (`STRATEGY.md` §7-1 ⑥.5 피라미딩): a
    /// pyramid leg no plan could price in advance — it is bought at a new high
    /// — joins the lot as a rung with its order already sent. New risk, so
    /// refused under a kill and while a full exit is in force, and validated
    /// against the lot's own books: in profit, at most three adds, each at
    /// most half the previous leg, every planned main/ladder rung finished
    /// first, and a raised stop that stays below the new average. Its fills
    /// raise the stop to `new_avg − 1R / new_qty`.
    PyramidRequested {
        /// Causal order.
        ordering: OrderingKey,
        /// The new rung's id; unique in the plan.
        rung_id: RungId,
        /// The order's limit (the decision price).
        limit: Price,
        /// Shares the order is sent for.
        qty: Qty,
        /// Idempotent order id the runtime assigns (`IMP-CODE-RULES` §7).
        order_id: OrderId,
    },
    /// A person asked to add to the lot (`plan/impl/STAGE-BOUNDARIES.md` §9-3, lead 6e
    /// 2026-10-15): a `PYRAMID` rung of the shares they asked, its order already sent. The
    /// quantity is the person's — the system's own sizing of its adds (`STRATEGY.md` §7-1 ×0.5
    /// of the previous leg, at most three) does not apply — and every safety line does: new
    /// risk refused under a kill and while a full exit is in force, every planned main/ladder
    /// rung finished first, one add at a time, and its price above the stop in force — below the
    /// average is the person's to choose, at or under the stop never
    /// ([`crate::Invariant::BelowInvalidation`], `AGENTS.md` §2's line, owner 2026-10-15). It is
    /// the one event that moves the 1R: raised by the add's own risk at the stop in force,
    /// `qty × (limit − stop)` ([`crate::human_add_budget`], owner-decision 9).
    HumanAddRequested {
        /// Causal order.
        ordering: OrderingKey,
        /// The new rung's id; unique in the plan.
        rung_id: RungId,
        /// The order's limit (the person's, or a market buy's ceiling).
        limit: Price,
        /// Shares the order is sent for.
        qty: Qty,
        /// Idempotent order id the runtime assigns (`IMP-CODE-RULES` §7).
        order_id: OrderId,
    },
    /// FLOW-1018 §1-5 (G-10, lead 10-18): the absorption add — a playbook lot that trimmed a
    /// third on a reduce filing, and whose instrument's absorption reclaim (F4) fired since, buys
    /// back at most the shares the trim sold, its order already sent. The one system add allowed
    /// under the average, by its own invariant block, never by a pyramid's or a person's: its
    /// price over the stop in force ([`crate::Invariant::BelowInvalidation`]), the stop already
    /// at or over the reclaim's floor (raised to it, never lowered to make room — `AGENTS.md`
    /// §2), at most the trim's sold shares, and the 1R frozen: the add's whole fill keeps the
    /// lot's open risk within it ([`crate::Invariant::RiskBudgetFixed`]). Every new-risk
    /// refusal of an add applies (a kill, a full exit in force, an unknown buy or recovery, one
    /// add at a time, the plan finished first, three adds). A structure confirmed, a risk cap,
    /// once a filing: the opposite of an impulsive average-down.
    AbsorbAddRequested {
        /// Causal order.
        ordering: OrderingKey,
        /// The new rung's id; unique in the plan.
        rung_id: RungId,
        /// The order's limit (the decision price).
        limit: Price,
        /// Shares the order is sent for.
        qty: Qty,
        /// Idempotent order id the runtime assigns (`IMP-CODE-RULES` §7).
        order_id: OrderId,
        /// What the add answers ([`AbsorbGrant`]).
        grant: AbsorbGrant,
    },
    /// A `PLANNED` rung is written off before any order was sent for it
    /// ([`crate::RungStatus::Discarded`]). Nothing is cancelled or released:
    /// the rung held a conditional claim only.
    RungDiscarded {
        /// Causal order.
        ordering: OrderingKey,
        /// Index into [`crate::PlannedLadder::rungs`].
        tranche_idx: usize,
    },
    /// A planned ladder leg whose `DAY` order ended with nothing bought
    /// ([`crate::RungStatus::Reaped`], no fill) is planned again at the same
    /// price and size (`STRATEGY.md` §4-1 "미체결 DAY leg 는 재무장"). It sends
    /// nothing: the leg holds a conditional claim again until a later
    /// `AddRequested` sends it. Only a `LADDER` rung that bought nothing, on a
    /// lot that can still add (open or reducing, kill latch clear).
    RungRearmed {
        /// Causal order.
        ordering: OrderingKey,
        /// Index into [`crate::PlannedLadder::rungs`].
        tranche_idx: usize,
    },
    /// A holding scenario revision lays a new generation of ladder legs (`STRATEGY.md` §7-3
    /// "새 E·새 다리", decision D3 2026-10-14): every ladder leg still `PLANNED` is written off
    /// and `legs` — strictly descending, each above the stop — join the plan as its next
    /// generation. It sends nothing: each leg is taken later by `AddRequested`. Refused on a
    /// lot that is closed, recovering or leaving, under an unknown buy or the kill latch,
    /// while a ladder leg's order is live, and when the legs' planned risk
    /// `Σ qty × (price − stop)` does not fit in the frozen 1R less what is committed.
    LadderRevised {
        /// Causal order.
        ordering: OrderingKey,
        /// The scenario revision the legs are laid for (its tape link id); required.
        scenario_revision_link: String,
        /// The new legs, highest first.
        legs: Vec<RevisedLeg>,
    },
    /// A person's `ADD` in legs (owner ticket design 2026-10-19): its legs after the first —
    /// strictly descending, each above the stop in force
    /// ([`crate::Invariant::BelowInvalidation`]) — join the plan as its next generation of
    /// `PLANNED` ladder legs of the person's shares, each carrying its own per-share risk at the
    /// stop ([`crate::LadderRung::human_risk`]), and the 1R rises by that risk, `Σ qty × (price −
    /// stop)` — owner-decision 9's raise for an add that is planned rather than sent; a leg that
    /// ends unbought gives its risk back and one re-armed takes it again. It sends nothing: each
    /// leg is taken later by `AddRequested`, as any planned leg. Refused as new risk is — a lot
    /// closed, recovering or leaving, an unknown buy, the kill latch — and while the plan's own
    /// ladder legs or main entry are planned or live (one plan at a time).
    HumanLegsPlanned {
        /// Causal order.
        ordering: OrderingKey,
        /// The legs, highest first.
        legs: Vec<RevisedLeg>,
    },
    /// FLOW-1018 §1-7: the lot's price first reached TP1 — `qty` of its shares (half) are
    /// guarded at `line` (`TP1 − ⌈0.3·D⌉`, [`crate::Tp1Guard`]). Refused on a lot that is closed,
    /// recovering or not `OPEN` (a sale works), while a buy of it works (its entry or a leg — the
    /// quantity would still move), with a guard already set, a quantity outside `[1, held − 1]`,
    /// a line off the lot's price grid, no stop, or no link. A line at or under the stop is kept:
    /// the guarded shares' stop is the higher of the two.
    Tp1GuardSet {
        /// Causal order.
        ordering: OrderingKey,
        /// The guarded shares.
        qty: Qty,
        /// Their stop.
        line: Price,
        /// The decision's tape link id (the TP1 touch); required.
        link: String,
    },
    /// FLOW-1018 §1-7: the registered sale `order_id` sells the guarded shares — the guard's stop
    /// sale or TP2 — so its fills leave the guard ([`crate::Tp1Guard`]). Refused without a guard,
    /// for an order that is no working sale of the lot or sells more than the guard holds, and
    /// while another sale is bound to the guard.
    Tp1GuardOrder {
        /// Causal order.
        ordering: OrderingKey,
        /// The bound sale.
        order_id: OrderId,
    },
    /// Someone asked to cancel a working buy order — a planned rung's, or the
    /// lot's entry order.
    CancelRequested {
        /// Causal order.
        ordering: OrderingKey,
        /// Order to cancel.
        order_id: OrderId,
    },
    /// Someone asked to leave the position: a full sell of what is held, and
    /// every working buy asked to cancel. A lot that holds nothing yet is left
    /// by that cancel alone.
    ExitRequested {
        /// Causal order.
        ordering: OrderingKey,
        /// Why.
        reason: ExitReason,
    },
    /// Someone asked to change the horizon tag. Only `SWING -> ACCUMULATE`,
    /// only while not losing (`STRATEGY.md` §7-3).
    SleeveChangeRequested {
        /// Causal order.
        ordering: OrderingKey,
        /// Requested sleeve.
        to: Sleeve,
    },
    /// The kill switch changed.
    Kill {
        /// Causal order.
        ordering: OrderingKey,
        /// `true` = engaged.
        engaged: bool,
    },
    /// Time advanced. The only clock this crate has.
    Clock {
        /// Causal order.
        ordering: OrderingKey,
        /// Engine time, ns since the unix epoch.
        now_ns: i64,
    },
    /// A capital action re-bases the lot by one share factor (`plan/LIVE.md` LIVE-12):
    /// a split, reverse split, bonus issue or capital reduction by consolidation,
    /// `qty_num / qty_den` new shares per old one, prices by the reciprocal. Issued by
    /// the runner before the action's first session on the new basis, from the ledger
    /// row knowable then; the same action with a later revision is a correction.
    CorporateAction {
        /// Causal order.
        ordering: OrderingKey,
        /// Ledger action id.
        action_id: String,
        /// Ledger revision.
        revision: u32,
        /// First session on the new basis (`Date32`, market-local).
        ex_date: i32,
        /// New shares.
        qty_num: i64,
        /// Old shares.
        qty_den: i64,
    },
    /// The broker's holding of the lot's pair (FIX-1025 A10, 정민님 2026-10-25 "보유·평단·현금의
    /// 정답은 증권사 조회 값"): the shares and their purchase cost an answer states that no fill
    /// of the pair is known to follow. The book takes them ([`crate::reduce_position`]).
    BrokerRestated {
        /// Causal order.
        ordering: OrderingKey,
        /// Shares the broker holds for this lot (the pair's holding less the pair's other lots).
        qty: Qty,
        /// What the broker states those shares cost (its purchase amount), at the lot's money
        /// scale.
        cost_basis: Money,
    },
    /// A new mark and, when one is confirmed, the structural level under it.
    MarketData {
        /// Causal order.
        ordering: OrderingKey,
        /// Last traded price.
        last: Price,
        /// Confirmed structural low, for structure-first break-even
        /// (`STRATEGY.md` §7-1 "본절 arm: 구조 우선").
        structure_low: Option<Price>,
    },
}

/// One leg a [`PositionEvent::LadderRevised`] lays.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct RevisedLeg {
    /// The new rung's id; unique in the plan.
    pub id: RungId,
    /// The leg's price.
    pub trigger_price: Price,
    /// The leg's planned size.
    pub planned_qty: Qty,
}

impl PositionEvent {
    /// Causal ordering key, present on every variant.
    pub const fn ordering(&self) -> &OrderingKey {
        match self {
            PositionEvent::Fill { ordering, .. }
            | PositionEvent::PartialFill { ordering, .. }
            | PositionEvent::ExitOrderSubmitted { ordering, .. }
            | PositionEvent::ExitOrderCancelled { ordering, .. }
            | PositionEvent::CancelAck { ordering, .. }
            | PositionEvent::CancelRejected { ordering, .. }
            | PositionEvent::LostAck { ordering, .. }
            | PositionEvent::Reconciled { ordering, .. }
            | PositionEvent::StopUpdateRequested { ordering, .. }
            | PositionEvent::AddRequested { ordering, .. }
            | PositionEvent::PyramidRequested { ordering, .. }
            | PositionEvent::HumanAddRequested { ordering, .. }
            | PositionEvent::AbsorbAddRequested { ordering, .. }
            | PositionEvent::RungDiscarded { ordering, .. }
            | PositionEvent::RungRearmed { ordering, .. }
            | PositionEvent::LadderRevised { ordering, .. }
            | PositionEvent::HumanLegsPlanned { ordering, .. }
            | PositionEvent::Tp1GuardSet { ordering, .. }
            | PositionEvent::Tp1GuardOrder { ordering, .. }
            | PositionEvent::CancelRequested { ordering, .. }
            | PositionEvent::ExitRequested { ordering, .. }
            | PositionEvent::SleeveChangeRequested { ordering, .. }
            | PositionEvent::Kill { ordering, .. }
            | PositionEvent::Clock { ordering, .. }
            | PositionEvent::CorporateAction { ordering, .. }
            | PositionEvent::BrokerRestated { ordering, .. }
            | PositionEvent::MarketData { ordering, .. } => ordering,
        }
    }

    /// Stable contract string for logs and reason codes.
    pub const fn kind_code(&self) -> &'static str {
        match self {
            PositionEvent::Fill { .. } => "FILL",
            PositionEvent::PartialFill { .. } => "PARTIAL_FILL",
            PositionEvent::ExitOrderSubmitted { .. } => "EXIT_ORDER_SUBMITTED",
            PositionEvent::ExitOrderCancelled { .. } => "EXIT_ORDER_CANCELLED",
            PositionEvent::CancelAck { .. } => "CANCEL_ACK",
            PositionEvent::CancelRejected { .. } => "CANCEL_REJECTED",
            PositionEvent::LostAck { .. } => "LOST_ACK",
            PositionEvent::Reconciled { .. } => "RECONCILED",
            PositionEvent::StopUpdateRequested { .. } => "STOP_UPDATE_REQUESTED",
            PositionEvent::AddRequested { .. } => "ADD_REQUESTED",
            PositionEvent::PyramidRequested { .. } => "PYRAMID_REQUESTED",
            PositionEvent::HumanAddRequested { .. } => "HUMAN_ADD_REQUESTED",
            PositionEvent::AbsorbAddRequested { .. } => "ABSORB_ADD_REQUESTED",
            PositionEvent::RungDiscarded { .. } => "RUNG_DISCARDED",
            PositionEvent::RungRearmed { .. } => "RUNG_REARMED",
            PositionEvent::LadderRevised { .. } => "LADDER_REVISED",
            PositionEvent::HumanLegsPlanned { .. } => "HUMAN_LEGS_PLANNED",
            PositionEvent::Tp1GuardSet { .. } => "TP1_GUARD_SET",
            PositionEvent::Tp1GuardOrder { .. } => "TP1_GUARD_ORDER",
            PositionEvent::CancelRequested { .. } => "CANCEL_REQUESTED",
            PositionEvent::ExitRequested { .. } => "EXIT_REQUESTED",
            PositionEvent::SleeveChangeRequested { .. } => "SLEEVE_CHANGE_REQUESTED",
            PositionEvent::Kill { .. } => "KILL",
            PositionEvent::Clock { .. } => "CLOCK",
            PositionEvent::CorporateAction { .. } => "CORPORATE_ACTION",
            PositionEvent::BrokerRestated { .. } => "BROKER_RESTATED",
            PositionEvent::MarketData { .. } => "MARKET_DATA",
        }
    }
}
