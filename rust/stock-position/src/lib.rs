//! `stock-position` — the pure position-lifecycle reducer (S8 D ②, IMP-40 §16).
//!
//! Everything here is a **pure transition**: no I/O, no filesystem, no network,
//! no broker client and no clock read. Wall-clock time enters only as
//! [`PositionEvent::Clock`], exactly as `IMP-CODE-RULES` §4 requires, so a
//! deadline test is a value in a fixture rather than a `sleep`.
//!
//! # Shape
//!
//! ```text
//! reduce_position(state, event, ctx, policy)
//!   -> Result<Transition<PositionState, PositionIntent>, PositionError>
//! ```
//!
//! The reducer is the only place that changes quantity, cost basis, the stop
//! and the capital reservation. A [`PositionPolicy`] rides on top and may only
//! move the stop and the phase; every other field is out of its reach
//! ([`safety::check_policy_scope`]). Invariants are checked **before** the
//! policy runs (the incoming state must be well formed) and **again** on what
//! it returns, so a policy cannot widen a stop, invent an unplanned add or buy
//! under a kill even if it tries.
//!
//! A lot is opened one of two ways: by an opening fill already applied
//! ([`PositionState::open`]), or at the moment its entry order is sent
//! ([`PositionState::open_entry`]) — nothing held, one [`EntryOrder`] working,
//! and every later fill of that order attributed to it by its broker order id.
//!
//! # The seven position invariants
//!
//! `STRATEGY.md` §7 and `.claude/rules/architecture.md` "포지션 관리 원칙" fix
//! seven rules. They are enforced by construction where a type can carry them
//! and by [`safety::check_invariants`] where it cannot:
//!
//! 1. A stop is never widened to avoid a loss — [`Invariant::StopRaiseOnly`].
//! 2. A long stop only rises — [`PositionEvent::StopUpdateRequested`] with a
//!    lower price is refused, and [`PositionIntent`] has no "lower the stop"
//!    variant at all.
//! 3. A wider stop means fewer shares: the 1R budget is frozen at entry
//!    ([`PositionState::initial_risk_1r`]) and every add is capped by the
//!    linear headroom formula, the integer form of `risk_sizer`'s
//!    `qty = floor(risk_amount / per_share_risk)`.
//! 4. Averaging down happens only on a pre-declared ladder rung
//!    ([`Invariant::PlannedLadderOnly`]); an impulsive add has no rung to name.
//! 5. Pyramiding is allowed while in profit, inside the same frozen budget —
//!    the mandatory stop raise `new_stop = new_avg − 1R / new_qty` is computed
//!    by the reducer, not by the policy.
//! 6. Stops are structural and pre-planned, may be pulled forward while held,
//!    and may never be pushed back — same enforcement as 1 and 2.
//! 7. Promotion runs `SWING → ACCUMULATE` only, never while losing, never in
//!    reverse ([`Invariant::SleeveDowngrade`], [`Invariant::PromotionWhileLosing`]).
//!
//! # Numbers
//!
//! Price, quantity and money are [`stock_domain::numeric::Fixed`] integers.
//! There is no `f64` price, quantity or money field anywhere in this crate
//! (`IMP-CODE-RULES` §3). Quantities are whole shares (`scale == 0`), and money
//! shares the price scale so that `qty × price` is an exact integer product —
//! the same convention `risk_sizer::notional_of` uses.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// Declares a contract enum with a stable `code()` string, `Display`,
/// `from_code()`, `ALL` in declaration order and serde through `code()`.
///
/// `stock-domain` has the same macro but keeps it crate-private, so it cannot
/// be reused from here; this is a local copy, not a second vocabulary. The
/// enums it declares are this crate's own (position phase, sleeve, reason
/// codes) — no `stock-domain` enum is redeclared.
macro_rules! code_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $code:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(
            Copy, Clone, Debug, PartialEq, Eq, Hash,
            ::serde::Serialize, ::serde::Deserialize
        )]
        pub enum $name {
            $(
                $(#[$vmeta])*
                #[serde(rename = $code)]
                $variant
            ),+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: [$name; [$($code),+].len()] = [ $( $name::$variant ),+ ];

            /// Stable contract string shared by schema, storage and reports.
            pub const fn code(self) -> &'static str {
                match self {
                    $( $name::$variant => $code ),+
                }
            }

            /// Parses a contract string. Unknown input is an error, never a default.
            pub fn from_code(code: &str)
                -> ::core::result::Result<Self, $crate::error::PositionError>
            {
                match code {
                    $( $code => Ok($name::$variant), )+
                    other => Err($crate::error::PositionError::UnknownCode(
                        other.to_string(),
                    )),
                }
            }
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(self.code())
            }
        }
    };
}

pub mod arbitration;
pub mod capital;
pub mod error;
pub mod event;
pub mod fill;
pub mod intent;
pub mod policies;
pub mod policy;
pub mod reducer;
pub mod safety;
pub mod state;

pub use arbitration::{
    AccountId, AccountSnapshot, Allocation, AllocationRecord, ArbitrationRequest,
    ConcentrationLimits, DenialReason, Grant, PositionExposure, RequestId, SectorId, arbitrate,
};
pub use capital::{Reservation, ReservationClass, SagaState};
pub use error::{Invariant, PositionError};
pub use event::{AbsorbGrant, BrokerTruth, ExitReason, PositionEvent, ReconciledOrder, RevisedLeg};
pub use fill::{
    FILL_FACT_FIELDS, FillFacts, FillFactsError, FillLedger, FillLedgerError, FillVerdict,
};
pub use intent::{PositionIntent, Purpose, ReasonCode, Side, Transition};
pub use policies::{
    ForecastLean, LadderStage, ManageFacts, ManageFactsInput, Proposal, PyramidFacts,
    RESCENARIO_NOT_READY, Ratio, Rule, StrategyParams, StrategyPolicy, Tp1Anchor, align_limit,
    align_stop,
};
pub use policy::{HoldPolicy, PolicyContext, PositionPolicy, PromotionGate};
pub use reducer::{attribute_broker_holding, human_add_budget, reduce_position};
pub use state::{
    AbsorbMark, BasisRebase, EntryOpen, EntryOrder, ExitOrder, FillId, KillState, LadderQuantities,
    LadderRung, LotOrigin, OrderId, OrderProgress, PlannedLadder, PositionOpen, PositionPhase,
    PositionState, PyramidBook, QTY_FACTOR_TERM_LIMIT, QtyFactor, RebaseCorrection, RebaseStatus,
    RungId, RungKind, RungStatus, Sleeve, Tp1Guard,
};
