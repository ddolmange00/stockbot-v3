//! ③ 가격 ≤ stop — the protective exit, highest precedence on a live tick.
//!
//! Port of `stockbot/position/position_manager.py` branch 3
//! (`if price <= position.current_stop: FULL_EXIT reason="stop_hit"`).
//!
//! One comparison, in its own module because it is the top of the §7-1 lattice
//! and `.claude/rules/architecture.md` treats the exit path as the one branch
//! that must never be gated behind anything else. The reducer's
//! [`crate::PositionEvent::MarketData`] handler arms the `PM_PROTECTION`
//! deadline on the same breach; the deadline is the backstop that makes "we
//! noticed and nothing happened" impossible to leave silent, and this rule is
//! the action that normally beats it to the punch.

use stock_domain::numeric::Price;

/// Whether the mark is at or below the stop.
///
/// Inclusive, exactly as Python: a mark that *touches* the stop is a hit. Prices
/// on different scales compare `false`, because a cross-scale comparison of raw
/// integers is meaningless and "no breach" is the reading that does not invent
/// an exit; the caller has already refused a mark whose scale disagrees with the
/// ledger ([`crate::PositionError::ScaleMismatch`]), so this is belt and braces.
pub fn stop_breached(mark: Price, stop: Price) -> bool {
    mark.scale() == stop.scale() && mark.raw() <= stop.raw()
}
