//! A live account's declared order caps (`[[live]]` `order_notional_cap`, `daily_new_risk_cap`;
//! `plan/impl/STAGE-BOUNDARIES.md` §9-1, lead 6e 2026-10-14): the one measure of a new-risk
//! order's notional and of a KST trade date's new risk, read on both sides of the hand-off.
//!
//! - The Toss venue's admit is the authority: it refuses a new-risk order whose notional is over
//!   the per-order cap, or that would take the day's new risk over the daily cap
//!   (`VENUE_ORDER_NOTIONAL_CAP`, `VENUE_DAILY_NEW_RISK_CAP`, never retried).
//! - The planner clips a live request to the same caps before it is handed off
//!   (`composition::plan`, `LiveCaps`), so no intent is burned on a refusal the venue would
//!   give. Both sides date a `BUY` by one instant, its send (G3 8th A-2, carry-over 4): the
//!   execution journal's first `Submitted` / `Unknown` event (`execution::sent_at`) — the
//!   venue counts every send that left at that instant (and a restarted venue by the same
//!   event in execd's copy), the runtime every live `BUY` whose event says it left on that day,
//!   `UNKNOWN`, working, filled and cancelled-after-it-left alike, and today every one not ended
//!   that has not left yet (it can only leave today or later). A `BUY` that ended without
//!   leaving — refused, never sent, cancelled before its send — counts on neither side; a
//!   cancelled remainder is not subtracted.
//!
//! A new-risk notional is the order's limit — for a `MARKET` order its plan's reservation price,
//! the bound its cash was reserved at — times its quantity, at the account's money scale (a
//! finer product rounded up: the conservative side for a cap). An order whose notional cannot be
//! stated closes the day's new risk (fail-closed for new entries only: a cap never holds a
//! protective exit, which is no `BUY`).

use stock_domain::numeric::{Price, Qty};
use stock_execution::OrderIntent;
use stock_position::Side;

/// The KST trade date of `at_ns`, `YYYYMMDD` — the day both caps are counted on.
///
/// This is the KST calendar date for every account, a US one included (per
/// contract, lead 6e 2026-10-14; recorded by safety audit 3 LOW-5, not
/// changed): the daily new-risk cap resets at KST midnight, 15:00 UTC — in the
/// middle of a US regular session (KST 22:30/23:30 to 05:00/06:00). One US
/// session's new risk is therefore counted on two KST dates, and the cap can
/// admit up to twice its amount across that one session: what was sent before
/// KST midnight no longer counts after it.
pub fn trade_date(at_ns: i64) -> String {
    super::kis_venue::kst_date(at_ns)
}

/// `price × qty` at `money_scale`: exact, or rounded up when the product is finer; `None` when it
/// overflows.
pub fn notional(price: Price, qty: Qty, money_scale: u8) -> Option<i128> {
    let product = i128::from(price.raw()).checked_mul(i128::from(qty.raw()))?;
    let scale = price.scale().checked_add(qty.scale())?;
    if money_scale >= scale {
        product.checked_mul(10_i128.checked_pow(u32::from(money_scale - scale))?)
    } else {
        let factor = 10_i128.checked_pow(u32::from(scale - money_scale))?;
        Some(product.div_euclid(factor) + i128::from(product.rem_euclid(factor) != 0))
    }
}

/// The new-risk notional of `order` at `money_scale` (module doc): its limit, or for a `MARKET`
/// order `reservation_price`, times its quantity.
///
/// # Errors
///
/// A `MARKET` order with no reservation price stated, or a notional that overflows.
pub fn new_risk_notional(
    order: &OrderIntent,
    reservation_price: Option<Price>,
    money_scale: u8,
) -> Result<i128, String> {
    let price = order
        .limit_price()
        .or(reservation_price)
        .ok_or("a new-risk MARKET order without its reservation price has no notional")?;
    notional(price, order.qty(), money_scale)
        .ok_or_else(|| "the notional cannot be stated at the money scale".to_owned())
}

/// The new risk of KST trade date `day` at `money_scale`: the notional of every `BUY` of `orders`
/// — each `(order, its plan's reservation price, the instant it counts at)` — whose instant falls
/// on that day, each counted once by the caller. A `BUY` whose notional cannot be stated closes
/// the day (`i128::MAX`).
pub fn day_new_risk<'a>(
    orders: impl IntoIterator<Item = (&'a OrderIntent, Option<Price>, i64)>,
    day: &str,
    money_scale: u8,
) -> i128 {
    orders
        .into_iter()
        .filter(|(order, _, at_ns)| order.side() == Side::Buy && trade_date(*at_ns) == day)
        .map(|(order, reservation, _)| {
            new_risk_notional(order, reservation, money_scale).unwrap_or(i128::MAX)
        })
        .fold(0_i128, i128::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(raw: i64, scale: u8) -> Price {
        Price::new(raw, scale).unwrap()
    }

    fn qty(raw: i64, scale: u8) -> Qty {
        Qty::new(raw, scale).unwrap()
    }

    /// A product at the money scale is exact; a finer one is rounded up, never down.
    #[test]
    fn a_notional_is_exact_or_rounded_up() {
        assert_eq!(notional(price(10_010, 0), qty(54, 0), 0), Some(540_540));
        assert_eq!(notional(price(15_025, 2), qty(3, 0), 2), Some(45_075));
        assert_eq!(notional(price(15_025, 2), qty(3, 0), 4), Some(4_507_500));
        assert_eq!(notional(price(15_025, 2), qty(3_1, 1), 2), Some(46_578));
        assert_eq!(notional(price(10_000, 0), qty(5, 1), 0), Some(5_000));
    }

    /// The KST trade date turns at KST midnight, 15:00 UTC.
    #[test]
    fn the_trade_date_is_kst() {
        let utc_14_59 = 1_760_367_540_000_000_000; // 2025-10-13 14:59 UTC
        assert_eq!(trade_date(utc_14_59), "20251013");
        assert_eq!(trade_date(utc_14_59 + 60_000_000_000), "20251014");
    }
}
