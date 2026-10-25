//! What the reducer produces.
//!
//! An intent is a *request*, never an action. Nothing here knows a broker
//! client, an account number or a transport; `stock-execd` owns broker writes
//! (`STRATEGY.md` §14 "집행 프로세스"), and this crate only says what it would
//! like done.
//!
//! The vocabulary itself carries two invariants:
//!
//! * There is no "lower the stop" variant. [`PositionIntent::StopMoved`]
//!   records a move and the reducer refuses a lower target, so a stop can only
//!   be widened by inventing a new intent kind — a visible change, not a quiet
//!   one.
//! * A buy intent must name the planned rung it came from
//!   ([`PositionIntent::order`]), so an impulsive add has nothing to fill in.

use stock_data::quant::limit_reaper::ReapTrigger;
use stock_domain::numeric::{Price, Qty};

use crate::error::PositionError;
use crate::state::{OrderId, RungId, Sleeve, whole_shares};

code_enum! {
    /// Order side.
    ///
    /// Declared here rather than reused: `stock-domain` only has the Protobuf
    /// `ipc::Side`, and `IMP-CODE-RULES` §1 forbids using a transport type as
    /// an execution type.
    pub enum Side {
        /// Buy.
        Buy => "BUY",
        /// Sell.
        Sell => "SELL",
    }
}

code_enum! {
    /// What an order is for. The gates read this, not the side alone: a
    /// `ProtectiveExit` passes a kill that a `Reduce` would also pass and an
    /// `Add` never would.
    pub enum Purpose {
        /// Take a planned rung (ladder leg or pyramid leg).
        Add => "ADD",
        /// Planned partial take-profit or trim.
        Reduce => "REDUCE",
        /// Risk-reducing exit: stop, kill flatten, protection fallback.
        ProtectiveExit => "PROTECTIVE_EXIT",
        /// Discretionary full exit.
        Exit => "EXIT",
    }
}

impl Purpose {
    /// Whether this purpose adds risk. New risk is what a kill and an unknown
    /// broker truth block; risk reduction is never blocked.
    pub const fn is_new_risk(self) -> bool {
        matches!(self, Purpose::Add)
    }
}

code_enum! {
    /// Why the reducer did what it did. One code per transition, stamped on
    /// the [`Transition`] so a decision tape can be read without re-running it.
    pub enum ReasonCode {
        /// Nothing to do for this event.
        NoChange => "NO_CHANGE",
        /// A capital action re-based the lot (LIVE-12).
        CorporateActionRebased => "CORPORATE_ACTION_REBASED",
        /// A later ledger revision corrected an applied capital action (LIVE-12).
        CorporateActionCorrected => "CORPORATE_ACTION_CORRECTED",
        /// The book was set to the broker's holding of the pair (FIX-1025 A10).
        BrokerRestated => "POSITION_BROKER_RESTATED",
        /// A fill was applied to the book.
        FillApplied => "FILL_APPLIED",
        /// A partial fill was applied; the remainder stays reserved.
        PartialFillApplied => "PARTIAL_FILL_APPLIED",
        /// A cancel was requested; nothing is released until the broker answers.
        CancelRequested => "CANCEL_REQUESTED",
        /// A cancel was acknowledged and the remainder released.
        CancelReleased => "CANCEL_RELEASED",
        /// The entry order's remainder was acknowledged cancelled, the lot
        /// holds no share and no other buy is live, so it closes — having
        /// never held one, or having sold every share it bought.
        EntryCancelled => "ENTRY_CANCELLED",
        /// The broker refused the cancel; the order is still working.
        CancelRefused => "CANCEL_REFUSED",
        /// The stop was raised.
        StopRaised => "STOP_RAISED",
        /// A planned rung was taken.
        TrancheAdded => "TRANCHE_ADDED",
        /// A reduce order was registered against the position, so its fills
        /// can be attributed to it (`GPT-AUTO-CHECK-0010` P0).
        ExitOrderRegistered => "EXIT_ORDER_REGISTERED",
        /// The broker confirmed a cancellation on a registered reduce order,
        /// so the shares it no longer promises are free for a later exit
        /// (`GPT-AUTO-CHECK-0010` 잔여, `plan/S8.md` D ④-c).
        ExitOrderCancelled => "EXIT_ORDER_CANCELLED",
        /// A working rung was cancelled.
        TrancheReaped => "TRANCHE_REAPED",
        /// A planned rung was written off before any order was sent for it.
        RungDiscarded => "RUNG_DISCARDED",
        /// A ladder leg whose order ended with nothing bought was planned
        /// again (`STRATEGY.md` §4-1 재무장).
        RungRearmed => "RUNG_REARMED",
        /// A holding scenario revision laid a new generation of ladder legs (D3).
        LadderRevised => "LADDER_REVISED",
        /// FLOW-1018 §1-7: the TP1 guard was set.
        Tp1GuardSet => "TP1_GUARD_SET",
        /// FLOW-1018 §1-7: a sale was bound to the TP1 guard.
        Tp1GuardOrderBound => "TP1_GUARD_ORDER_BOUND",
        /// FLOW-1018 §1-5: an absorption add joined the lot as a rung with its order sent.
        AbsorbAdded => "ABSORB_ADDED",
        /// The kill switch engaged: new risk is blocked and a cancel was
        /// *requested* for every working buy. Nothing is cancelled until the
        /// broker acknowledges it.
        KillRequested => "KILL_REQUESTED",
        /// The kill switch cleared.
        KillCleared => "KILL_CLEARED",
        /// A protective exit was emitted.
        ProtectiveExit => "PROTECTIVE_EXIT",
        /// A discretionary exit was emitted.
        ExitEmitted => "EXIT_EMITTED",
        /// The `PM_PROTECTION` deadline was missed; the fallback protective
        /// action was emitted rather than abstaining.
        ProtectionDeadlineMissed => "PROTECTION_DEADLINE_MISSED",
        /// Broker truth is unknown; the book is frozen and no intent is emitted.
        AwaitingReconcile => "AWAITING_RECONCILE",
        /// Reconciliation replaced the book with broker truth.
        Reconciled => "RECONCILED",
        /// The lot was promoted `SWING -> ACCUMULATE`.
        SleevePromoted => "SLEEVE_PROMOTED",
        /// A new mark was recorded.
        MarkUpdated => "MARK_UPDATED",
        /// The engine clock advanced.
        ClockAdvanced => "CLOCK_ADVANCED",
    }
}

/// One request the reducer would like executed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum PositionIntent {
    /// An order request. Built through [`PositionIntent::order`] so that an
    /// `ADD` without a rung cannot be constructed.
    OrderIntent {
        /// Buy or sell.
        side: Side,
        /// Shares.
        qty: Qty,
        /// Limit price; `None` means the execution layer chooses
        /// (`STRATEGY.md` §14 "호가 기반 지정가 집행").
        limit: Option<Price>,
        /// What the order is for.
        purpose: Purpose,
        /// Planned rung, required for `ADD`.
        rung: Option<RungId>,
    },
    /// The stop moved. `to` is always above `from`.
    StopMoved {
        /// Previous stop, `None` when there was none.
        from: Option<Price>,
        /// New stop.
        to: Price,
    },
    /// Cancel a working planned rung, with the reason from the shared
    /// `stock_data::quant::limit_reaper` vocabulary.
    ReapRung {
        /// Rung to cancel.
        rung: RungId,
        /// Why.
        trigger: ReapTrigger,
    },
    /// Cancel the working entry order ([`crate::EntryOrder`]), with the reason
    /// from the same vocabulary a rung uses.
    ///
    /// The entry is not a rung — a lot opened at submission carries it beside
    /// its add plan, not in it — so it is named by its broker order id rather
    /// than by a [`RungId`].
    CancelEntry {
        /// Entry order to cancel.
        order_id: OrderId,
        /// Why.
        trigger: ReapTrigger,
    },
    /// The horizon tag changed. Provenance (pin, scenario) is untouched.
    SleevePromoted {
        /// Previous sleeve.
        from: Sleeve,
        /// New sleeve.
        to: Sleeve,
    },
    /// Explicitly nothing, with the reason.
    NoOp {
        /// Why nothing was done.
        reason: ReasonCode,
    },
}

impl PositionIntent {
    /// Builds an order intent, refusing the two shapes that must not exist:
    /// a non-positive quantity, and an `ADD` that names no planned rung.
    pub fn order(
        side: Side,
        qty: Qty,
        limit: Option<Price>,
        purpose: Purpose,
        rung: Option<RungId>,
    ) -> Result<PositionIntent, PositionError> {
        whole_shares("intent.qty", qty)?;
        if qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "intent.qty",
                "must be positive",
            ));
        }
        if purpose == Purpose::Add && rung.is_none() {
            return Err(PositionError::UnplannedAdd(
                "an ADD order must name a planned rung".to_string(),
            ));
        }
        if purpose == Purpose::Add && side != Side::Buy {
            return Err(PositionError::invalid_field(
                "intent.purpose",
                "ADD is a buy",
            ));
        }
        Ok(PositionIntent::OrderIntent {
            side,
            qty,
            limit,
            purpose,
            rung,
        })
    }

    /// The purpose, when this intent is an order.
    pub const fn purpose(&self) -> Option<Purpose> {
        match self {
            PositionIntent::OrderIntent { purpose, .. } => Some(*purpose),
            _ => None,
        }
    }

    /// The side, when this intent is an order.
    pub const fn side(&self) -> Option<Side> {
        match self {
            PositionIntent::OrderIntent { side, .. } => Some(*side),
            _ => None,
        }
    }

    /// Whether this intent would add risk.
    pub const fn adds_risk(&self) -> bool {
        match self {
            PositionIntent::OrderIntent { purpose, .. } => purpose.is_new_risk(),
            _ => false,
        }
    }
}

/// The result of one pure transition: the next state, what it wants done, and
/// why.
///
/// `IMP-40` §16 returns `Vec<PositionIntent>` and `IMP-CODE-RULES` §4 returns
/// `Transition<PositionState, PositionIntent>`. This crate takes the
/// `IMP-CODE-RULES` shape (lead decision, `plan/S8.md` §D): if the next state
/// is not returned, the caller applies the transition by hand and the
/// transition rules leak out of the reducer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition<S, I> {
    /// State after the event.
    pub next: S,
    /// What the reducer wants done, in emission order.
    pub intents: Vec<I>,
    /// Why.
    pub reason: ReasonCode,
}

impl<S, I> Transition<S, I> {
    /// A transition that changes state but asks for nothing.
    pub fn quiet(next: S, reason: ReasonCode) -> Transition<S, I> {
        Transition {
            next,
            intents: Vec::new(),
            reason,
        }
    }
}
