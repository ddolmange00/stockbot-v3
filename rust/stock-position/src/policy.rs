//! The discretionary layer: trailing, break-even, take-profit ladders.
//!
//! A [`PositionPolicy`] runs **after** the reducer has applied the mechanical
//! consequences of an event and **before** the invariants are re-checked. It
//! may move the stop and the phase and add intents; it may not touch quantity,
//! cost basis, the 1R budget, the plan, the reservation or the kill latch
//! ([`crate::safety::check_policy_scope`]).
//!
//! That split is the point: the rules that must hold for every strategy live in
//! the reducer, and the rules that differ per package live here. A package
//! cannot buy its way past a kill or widen a stop by supplying its own policy.

use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy};

use crate::error::PositionError;
use crate::event::PositionEvent;
use crate::intent::{PositionIntent, ReasonCode, Transition};
use crate::state::PositionState;

/// The §7-3 promotion gate inputs the position itself cannot know.
///
/// `market_direction_pass` is deliberately `Option`: `STRATEGY.md` §7-2 says an
/// unknown index state means **hold**, not pass. `None` therefore blocks the
/// promotion exactly as `Some(false)` does, and the two are distinguishable in
/// a report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PromotionGate {
    /// How many HIDDEN_GEM conditions are met. §7-3 requires at least three.
    pub hidden_gem_conditions: u8,
    /// Whether the benchmark direction gate passed. `None` = unknown = block.
    pub market_direction_pass: Option<bool>,
    /// Whether TP1 (+1R) has actually been realised on this lot.
    pub tp1_realised: bool,
}

impl PromotionGate {
    /// A gate that blocks everything — the honest default when nothing is known.
    pub const fn blocked() -> PromotionGate {
        PromotionGate {
            hidden_gem_conditions: 0,
            market_direction_pass: None,
            tp1_realised: false,
        }
    }

    /// `TP1 실현 ∧ HIDDEN_GEM ≥ 3 ∧ 시장 방향 게이트 통과` (`STRATEGY.md` §7-3).
    pub const fn allows_promotion(&self) -> bool {
        self.tp1_realised
            && self.hidden_gem_conditions >= 3
            && matches!(self.market_direction_pass, Some(true))
    }

    /// Which conjunct failed, for the refusal message.
    pub const fn first_unmet(&self) -> &'static str {
        if !self.tp1_realised {
            "TP1 not realised"
        } else if self.hidden_gem_conditions < 3 {
            "fewer than three HIDDEN_GEM conditions"
        } else {
            "benchmark direction gate not passed"
        }
    }
}

/// Ambient facts a position does not own but a decision needs.
///
/// The position's own clock and mark live in [`PositionState`] because events
/// move them; everything here is supplied per call by the runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyContext {
    quality: Quality,
    protection_deadline: Deadline,
    promotion_gate: PromotionGate,
    /// The market whose tick grid a stop the reducer raises to hold the frozen
    /// 1R (`new_avg − 1R / new_qty`) is rounded **up** onto. `None` = no grid
    /// known: the exact level, as before.
    tick_market: Option<MarketId>,
}

impl PolicyContext {
    /// Builds a context, refusing a protection deadline that is not a
    /// `PM_PROTECTION` / `FALLBACK_PROTECTION` pair.
    ///
    /// `stock_domain::time::Deadline` already whitelists the combination; this
    /// check pins the *class* as well, so a position-management deadline cannot
    /// arrive carrying a `DISCOVERY` budget whose miss policy is `SKIP` — which
    /// is how protection would silently become optional.
    pub fn new(
        quality: Quality,
        protection_deadline: Deadline,
        promotion_gate: PromotionGate,
    ) -> Result<PolicyContext, PositionError> {
        if protection_deadline.class != DeadlineClass::PmProtection {
            return Err(PositionError::invalid_field(
                "policy_context.protection_deadline.class",
                "position management runs under PM_PROTECTION",
            ));
        }
        if protection_deadline.miss_policy != MissPolicy::FallbackProtection {
            return Err(PositionError::invalid_field(
                "policy_context.protection_deadline.miss_policy",
                "PM_PROTECTION may only fall back to protection, never abstain",
            ));
        }
        Ok(PolicyContext {
            quality,
            protection_deadline,
            promotion_gate,
            tick_market: None,
        })
    }

    /// The same context with `market`'s tick grid for the 1R raise: a stop
    /// the reducer raises after a buy is rounded up onto the grid, so a breach
    /// — always a price on the grid — fires at or above the level that keeps
    /// the loss inside 1R, never a tick below it.
    pub const fn with_tick_market(mut self, market: MarketId) -> PolicyContext {
        self.tick_market = Some(market);
        self
    }

    /// The market whose tick grid the 1R raise lands on, when known.
    pub const fn tick_market(&self) -> Option<MarketId> {
        self.tick_market
    }

    /// Data quality behind this decision.
    pub const fn quality(&self) -> Quality {
        self.quality
    }

    /// The protection deadline.
    pub const fn protection_deadline(&self) -> &Deadline {
        &self.protection_deadline
    }

    /// Protection budget in nanoseconds.
    pub const fn protection_budget_ns(&self) -> i64 {
        (self.protection_deadline.deadline_ms as i64) * 1_000_000
    }

    /// The §7-3 promotion gate.
    pub const fn promotion_gate(&self) -> PromotionGate {
        self.promotion_gate
    }
}

/// The discretionary half of position management.
///
/// Pure: no I/O, no clock. `IMP-40` §16 passes the context and the policy
/// separately, which is the shape here.
pub trait PositionPolicy {
    /// Proposes the discretionary part of a transition.
    ///
    /// `state` is already the mechanically-updated state. Returning
    /// `Transition::quiet(state.clone(), reason)` means "nothing to add".
    fn reduce(
        &self,
        state: &PositionState,
        event: &PositionEvent,
        ctx: &PolicyContext,
    ) -> Result<Transition<PositionState, PositionIntent>, PositionError>;
}

/// The neutral policy: it never proposes anything.
///
/// Used wherever the mechanical rules alone are under test, and as the safe
/// default for a lot whose package policy could not be loaded — a position with
/// no discretionary manager still keeps its stop, its kill gate and its
/// protection fallback, because those are the reducer's, not the policy's.
#[derive(Clone, Copy, Debug, Default)]
pub struct HoldPolicy;

impl PositionPolicy for HoldPolicy {
    fn reduce(
        &self,
        state: &PositionState,
        _event: &PositionEvent,
        _ctx: &PolicyContext,
    ) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
        Ok(Transition::quiet(state.clone(), ReasonCode::NoChange))
    }
}
