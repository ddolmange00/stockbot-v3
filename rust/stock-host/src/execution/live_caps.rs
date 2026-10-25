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
//! # The caps' two forms
//!
//! A cap is either an amount (`order_notional_cap = { raw, scale }`) or a share of the account's
//! broker evaluation (`order_notional_cap_ppm`, 정민님 2026-10-25 "입금액 비율로 자동": 30 % per
//! order, 100 % a day) — [`CapRule`]. A share is recomputed from the broker's fresh total at the
//! moment it is judged ([`cap_raw`]): the venue's admit from its own account answers, the planner
//! from the total the venue last sent (`BrokerBalanceFacts::total_eval`) — one function, one
//! number. No basis, or a basis out of its age, refuses with its own code
//! ([`LIVE_CAP_BASIS_ABSENT`], [`LIVE_CAP_BASIS_STALE`]) — never a cap read as 0 silently, never
//! no cap. A basis of 0 (an account with no deposit) is a cap of 0: every new-risk order is over
//! it, said with that figure. Toss's own per-order maximum (₩30억,
//! `toss_venue::TOSS_MAX_ORDER_AMOUNT_KRW`) bounds a KR per-order share below it.
//!
//! A new-risk notional is the order's limit — for a `MARKET` order its plan's reservation price,
//! the bound its cash was reserved at — times its quantity, at the account's money scale (a
//! finer product rounded up: the conservative side for a cap). An order whose notional cannot be
//! stated closes the day's new risk (fail-closed for new entries only: a cap never holds a
//! protective exit, which is no `BUY`).

use serde::{Deserialize, Serialize};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_execution::OrderIntent;
use stock_position::Side;

/// The one hundred percent of a share cap, in ppm.
pub const PPM: u32 = 1_000_000;

/// A share cap has no broker evaluation to be taken of: the venue holds no buying-power or no
/// holdings answer yet, or the planner was sent no total.
pub const LIVE_CAP_BASIS_ABSENT: &str = "LIVE_CAP_BASIS_ABSENT";
/// A share cap's broker evaluation is older than the account's `cash_max_age_ms` (or dated
/// after now).
pub const LIVE_CAP_BASIS_STALE: &str = "LIVE_CAP_BASIS_STALE";
/// A cap cannot be stated at the account's money scale (a share's evaluation negative or
/// overflowing, an amount at a finer scale).
pub const LIVE_CAP_BASIS_UNPRICED: &str = "LIVE_CAP_BASIS_UNPRICED";

/// One cap as `[[live]]` declares it (module doc, "The caps' two forms").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CapRule {
    /// The amount, at the account's money scale.
    Fixed(Money),
    /// A share of the account's broker evaluation, ppm in (0, [`PPM`]].
    Ratio(u32),
}

impl CapRule {
    /// Whether the rule can bound anything: an amount above 0, a share in (0, 100 %].
    pub fn valid(self) -> bool {
        match self {
            CapRule::Fixed(money) => money.raw() > 0,
            CapRule::Ratio(ppm) => ppm > 0 && ppm <= PPM,
        }
    }
}

/// The broker evaluation a share cap is taken of: the account's buying power plus its holdings'
/// market value in the account's currency, at the account's money scale (raw), and the older of
/// the two answers' instants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapBasis {
    /// The evaluation, raw at the money scale.
    pub total_raw: i128,
    /// When the older of its answers was received (wall ns).
    pub as_of_ns: i64,
}

/// Why a cap could not be stated: one of the `LIVE_CAP_BASIS_*` codes and what exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapRefused {
    /// The code.
    pub code: &'static str,
    /// What exactly (figures, never a secret).
    pub detail: String,
}

/// Where and when a cap is judged ([`cap_raw`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapAt {
    /// The account's money scale.
    pub money_scale: u8,
    /// The instant judged at (wall ns).
    pub now_ns: i64,
    /// How old a basis may be (the account's `cash_max_age_ms`, in ns).
    pub max_age_ns: i64,
    /// The account's market.
    pub market: MarketId,
}

/// The cap `rule` sets now, raw at `at.money_scale` (module doc): an amount as declared; a share
/// of `basis` (floored, so never above the share), refused without a basis or with one older than
/// `at.max_age_ns`. A KR per-order share (`per_order`) stays below Toss's per-order maximum
/// (`toss_venue::TOSS_MAX_ORDER_AMOUNT_KRW`: Toss refuses an order of ₩30억 or more whatever its
/// `confirmHighValueOrder`).
///
/// # Errors
///
/// [`LIVE_CAP_BASIS_ABSENT`], [`LIVE_CAP_BASIS_STALE`] or [`LIVE_CAP_BASIS_UNPRICED`], with the
/// figures.
pub fn cap_raw(
    rule: CapRule,
    basis: Option<CapBasis>,
    at: CapAt,
    per_order: bool,
) -> Result<i128, CapRefused> {
    let ppm = match rule {
        CapRule::Fixed(money) => {
            return money_at(money, at.money_scale).ok_or_else(|| CapRefused {
                code: LIVE_CAP_BASIS_UNPRICED,
                detail: format!(
                    "the declared cap {} at scale {} is not at the account's money scale {}",
                    money.raw(),
                    money.scale(),
                    at.money_scale
                ),
            });
        }
        CapRule::Ratio(ppm) => ppm,
    };
    let Some(basis) = basis else {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_ABSENT,
            detail: format!(
                "a cap of {} % of the broker evaluation, and no broker evaluation is held",
                ppm_text(ppm)
            ),
        });
    };
    let age = at.now_ns.saturating_sub(basis.as_of_ns);
    if basis.as_of_ns > at.now_ns || age > at.max_age_ns {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_STALE,
            detail: format!(
                "the broker evaluation was read at {} ({} ms before {}), older than {} ms or \
                 after now",
                basis.as_of_ns,
                age / 1_000_000,
                at.now_ns,
                at.max_age_ns / 1_000_000
            ),
        });
    }
    if basis.total_raw < 0 {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_UNPRICED,
            detail: format!("the broker evaluation {} is negative", basis.total_raw),
        });
    }
    let share = basis
        .total_raw
        .checked_mul(i128::from(ppm))
        .map(|product| product / i128::from(PPM))
        .ok_or_else(|| CapRefused {
            code: LIVE_CAP_BASIS_UNPRICED,
            detail: format!("{} % of {} overflows", ppm_text(ppm), basis.total_raw),
        })?;
    if per_order && at.market == MarketId::Kr {
        let bound = 10_i128
            .checked_pow(u32::from(at.money_scale))
            .and_then(|factor| {
                factor.checked_mul(i128::from(super::toss_venue::TOSS_MAX_ORDER_AMOUNT_KRW))
            })
            .map(|limit| limit - 1);
        if let Some(bound) = bound {
            return Ok(share.min(bound));
        }
    }
    Ok(share)
}

/// `money` at `money_scale`, exactly; `None` when that would drop a digit.
fn money_at(money: Money, money_scale: u8) -> Option<i128> {
    let raw = i128::from(money.raw());
    if money_scale >= money.scale() {
        raw.checked_mul(10_i128.checked_pow(u32::from(money_scale - money.scale()))?)
    } else {
        let factor = 10_i128.checked_pow(u32::from(money.scale() - money_scale))?;
        (raw % factor == 0).then(|| raw / factor)
    }
}

/// `ppm` as a percent with up to four decimals (`300000` → `30`, `12345` → `1.2345`).
pub fn ppm_text(ppm: u32) -> String {
    let whole = ppm / 10_000;
    let rest = ppm % 10_000;
    if rest == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{}", format!("{rest:04}").trim_end_matches('0'))
    }
}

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

    const NOW: i64 = 1_760_367_540_000_000_000;
    const AGE: i64 = 30_000_000_000;

    fn basis(total_raw: i128, age_ns: i64) -> Option<CapBasis> {
        Some(CapBasis {
            total_raw,
            as_of_ns: NOW - age_ns,
        })
    }

    fn at(money_scale: u8, market: MarketId) -> CapAt {
        CapAt {
            money_scale,
            now_ns: NOW,
            max_age_ns: AGE,
            market,
        }
    }

    fn kr(rule: CapRule, basis: Option<CapBasis>, per_order: bool) -> Result<i128, CapRefused> {
        cap_raw(rule, basis, at(0, MarketId::Kr), per_order)
    }

    /// 정민님 2026-10-25: 30 % per order and 100 % a day of the broker evaluation, floored; an
    /// amount stays the amount; a basis of 0 is a cap of 0.
    #[test]
    fn a_share_cap_is_the_share_of_the_fresh_evaluation() {
        assert_eq!(
            kr(CapRule::Ratio(300_000), basis(10_000_001, 0), true),
            Ok(3_000_000)
        );
        assert_eq!(
            kr(CapRule::Ratio(PPM), basis(10_000_001, AGE), false),
            Ok(10_000_001)
        );
        assert_eq!(kr(CapRule::Ratio(300_000), basis(0, 0), true), Ok(0));
        // US at money scale 4: $2.30 + $21.00 of holdings, 30 % = $6.99.
        let us = cap_raw(
            CapRule::Ratio(300_000),
            basis(233_000, 0),
            at(4, MarketId::Us),
            true,
        );
        assert_eq!(us, Ok(69_900));
        let fixed = CapRule::Fixed(Money::new(2_000_000, 0).unwrap());
        assert_eq!(kr(fixed, None, true), Ok(2_000_000));
    }

    /// No basis, a stale one, one dated after now, or a negative one refuses with its own code —
    /// never 0, never unlimited; an amount at a finer scale does not silently round.
    #[test]
    fn a_share_cap_without_a_fresh_basis_is_refused_with_its_code() {
        let code = |result: Result<i128, CapRefused>| result.map_err(|why| why.code);
        let share = CapRule::Ratio(300_000);
        assert_eq!(code(kr(share, None, true)), Err(LIVE_CAP_BASIS_ABSENT));
        assert_eq!(
            code(kr(share, basis(1_000, AGE + 1), true)),
            Err(LIVE_CAP_BASIS_STALE)
        );
        assert_eq!(
            code(kr(share, basis(1_000, -1), true)),
            Err(LIVE_CAP_BASIS_STALE)
        );
        assert_eq!(
            code(kr(share, basis(-1, 0), true)),
            Err(LIVE_CAP_BASIS_UNPRICED)
        );
        let finer = CapRule::Fixed(Money::new(15, 1).unwrap());
        assert_eq!(code(kr(finer, None, true)), Err(LIVE_CAP_BASIS_UNPRICED));
    }

    /// A KR per-order share stays below Toss's ₩30억 per-order maximum; the daily share and a US
    /// account are not bound by it.
    #[test]
    fn a_kr_per_order_share_stays_below_the_toss_maximum() {
        let all = CapRule::Ratio(PPM);
        assert_eq!(kr(all, basis(20_000_000_000, 0), true), Ok(2_999_999_999));
        assert_eq!(kr(all, basis(20_000_000_000, 0), false), Ok(20_000_000_000));
        let us = cap_raw(all, basis(20_000_000_000, 0), at(0, MarketId::Us), true);
        assert_eq!(us, Ok(20_000_000_000));
        assert!(CapRule::Ratio(PPM).valid() && CapRule::Ratio(1).valid());
        assert!(!CapRule::Ratio(0).valid() && !CapRule::Ratio(PPM + 1).valid());
        assert!(!CapRule::Fixed(Money::new(0, 0).unwrap()).valid());
        assert_eq!(ppm_text(300_000), "30");
        assert_eq!(ppm_text(12_345), "1.2345");
        assert_eq!(ppm_text(PPM), "100");
    }

    /// The KST trade date turns at KST midnight, 15:00 UTC.
    #[test]
    fn the_trade_date_is_kst() {
        let utc_14_59 = 1_760_367_540_000_000_000; // 2025-10-13 14:59 UTC
        assert_eq!(trade_date(utc_14_59), "20251013");
        assert_eq!(trade_date(utc_14_59 + 60_000_000_000), "20251014");
    }
}
