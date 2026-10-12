//! Order-path entry prices for the STR-32 playbooks (WP8, lead 46 2026-10-12, `plan/impl/STR-32-playbooks.md`).
//!
//! Every playbook entry is an `OrderKind::Limit` (no new order kind): a **marketable limit** is a limit priced
//! at `⌊base × (1 + chase)⌋` and a **retest limit** is a limit at a level. Two things the plan's formula leaves
//! out decide whether execd accepts the order at all:
//!
//! * **the tick grid** — preflight check 10 (`stock-execution` `check_tick_lot`) refuses a limit off the
//!   market's grid (`PriceNotTickAligned`). Flooring to whole won is not enough: the KRX grid steps by price band
//!   (1·5·10·50·100·500·1,000 won). [`marketable_buy_limit`] floors onto the grid of its own band with the
//!   order-path table ([`crate::tick::round_to_market_tick`], `RoundMode::Down` = the conservative buy direction);
//! * **the daily price limit** — no preflight check caps a limit at 상한가, and KIS refuses an order beyond it
//!   (a permanent rejection: no duplicate, but the entry is lost). [`marketable_buy_limit`] caps at the session's
//!   upper limit price when the market has one ([`kr_limit_prices`]).
//!
//! Integer arithmetic only ([`Price`] = `Fixed`): the chase is in basis points, the product is floored at the
//! price's own scale, then onto the tick. Sizing uses this same worst price (the factory's contract, STR-32 WP8
//! ④) so a fill never exceeds the planned risk.

use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, RoundMode};

use crate::error::KernelError;
use crate::tick::{is_tick_aligned, round_to_market_tick};

/// KRX daily price limit of common stock since 2015-06-15: ±30 % of the reference price
/// (`crate::price_limit` keeps the dated table for the screen; the order path only prices today's orders).
pub const KR_DAILY_LIMIT_BPS: i64 = 3_000;

const BPS: i64 = 10_000;

fn require_positive(name: &'static str, p: Price) -> Result<(), KernelError> {
    if p.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be > 0, got raw {} at scale {}", p.raw(), p.scale()),
        });
    }
    Ok(())
}

/// `raw × (10_000 + bps) / 10_000` at the same scale, floored (`up = false`) or ceiled (`up = true`).
fn scale_bps(p: Price, bps: i64, up: bool) -> Result<Price, KernelError> {
    let num = p
        .raw()
        .checked_mul(BPS + bps)
        .ok_or(KernelError::Overflow)?;
    let raw = if up {
        num.checked_add(BPS - 1)
            .ok_or(KernelError::Overflow)?
            .div_euclid(BPS)
    } else {
        num.div_euclid(BPS)
    };
    Ok(Fixed::new(raw, p.scale())?)
}

/// KRX 상한가·하한가 of a common stock whose reference price (기준가격, normally the previous close) is
/// `reference`: `reference × (1 ± 30 %)`, the upper truncated and the lower rounded up onto the tick grid of
/// its own price band, so both stay inside the ±30 % band.
///
/// `[U]` The rounding direction (호가가격단위 미만 절사 for the upper, 절상 for the lower) follows the KRX rule as
/// read for this module. It is not yet checked against a published day's 상한가·하한가 — a golden from the
/// KIS daily price fields (`stck_mxpr`·`stck_llam`) is to be added before the first paper order.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for `reference <= 0`, [`KernelError::Overflow`] when the product leaves
/// `i64`, and everything the tick table refuses.
pub fn kr_limit_prices(reference: Price) -> Result<(Price, Price), KernelError> {
    require_positive("reference", reference)?;
    let upper = round_to_market_tick(
        MarketId::Kr,
        scale_bps(reference, KR_DAILY_LIMIT_BPS, false)?,
        RoundMode::Down,
    )?;
    let lower = round_to_market_tick(
        MarketId::Kr,
        scale_bps(reference, -KR_DAILY_LIMIT_BPS, true)?,
        RoundMode::Up,
    )?;
    Ok((upper, lower))
}

/// The limit price of a marketable buy: `⌊base × (1 + chase_bps / 10_000)⌋` floored onto the tick grid of
/// `market`, then capped at `upper` (the session's upper limit price; `None` where the market has none, e.g.
/// US — LULD bands are not a fixed limit).
///
/// `chase_bps = 0` gives `base` floored onto the grid (never above `base`).
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for `base <= 0`, `upper <= 0` or an `upper` off the tick grid (a cap the
/// venue would refuse is not silently re-rounded), [`KernelError::Overflow`] when the product leaves `i64`, and
/// everything the tick table refuses.
pub fn marketable_buy_limit(
    market: MarketId,
    base: Price,
    chase_bps: u32,
    upper: Option<Price>,
) -> Result<Price, KernelError> {
    require_positive("base", base)?;
    let chased = round_to_market_tick(
        market,
        scale_bps(base, i64::from(chase_bps), false)?,
        RoundMode::Down,
    )?;
    let Some(cap) = upper else { return Ok(chased) };
    require_positive("upper", cap)?;
    let cap = cap.normalize_to(base.scale())?;
    if !is_tick_aligned(market, cap)? {
        return Err(KernelError::InvalidParameter {
            name: "upper",
            reason: format!(
                "upper limit raw {} at scale {} is off the {} tick grid",
                cap.raw(),
                cap.scale(),
                market.code()
            ),
        });
    }
    Ok(if chased.raw() > cap.raw() {
        cap
    } else {
        chased
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn won(v: i64) -> Price {
        Fixed::new(v, 0).unwrap()
    }
    fn usd4(raw: i64) -> Price {
        Fixed::new(raw, 4).unwrap()
    }

    #[test]
    fn a_chased_kr_price_is_floored_onto_the_grid_of_its_own_band() {
        // 19,990 × 1.005 = 20,089.95 → 20,089 → band 20,000–50,000 (tick 50) → 20,050. Flooring to whole won
        // (20,089) would be refused by preflight as off the grid.
        assert_eq!(
            marketable_buy_limit(MarketId::Kr, won(19_990), 50, None).unwrap(),
            won(20_050)
        );
        assert!(is_tick_aligned(MarketId::Kr, won(20_050)).unwrap());
        assert!(!is_tick_aligned(MarketId::Kr, won(20_089)).unwrap());
        // 71,500 × 1.003 = 71,714.5 → 71,714 → tick 100 → 71,700.
        assert_eq!(
            marketable_buy_limit(MarketId::Kr, won(71_500), 30, None).unwrap(),
            won(71_700)
        );
        // No chase = the base on the grid, never above it.
        assert_eq!(
            marketable_buy_limit(MarketId::Kr, won(71_550), 0, None).unwrap(),
            won(71_500)
        );
    }

    #[test]
    fn a_chase_above_the_upper_limit_is_capped_at_it() {
        let (upper, _) = kr_limit_prices(won(10_000)).unwrap();
        assert_eq!(upper, won(13_000));
        // 12,900 × 1.02 = 13,158 → tick 10 → 13,150 > 13,000 → 13,000.
        assert_eq!(
            marketable_buy_limit(MarketId::Kr, won(12_900), 200, Some(upper)).unwrap(),
            won(13_000)
        );
        // Under the cap the chased price stands.
        assert_eq!(
            marketable_buy_limit(MarketId::Kr, won(12_000), 50, Some(upper)).unwrap(),
            won(12_060)
        );
    }

    #[test]
    fn kr_limit_prices_stay_inside_thirty_percent_on_the_grid() {
        // 71,500 × 1.3 = 92,950 → tick 100 → 92,900 (truncated); × 0.7 = 50,050 → tick 100 → 50,100 (rounded up).
        assert_eq!(
            kr_limit_prices(won(71_500)).unwrap(),
            (won(92_900), won(50_100))
        );
        // Band edge: 1,540 × 1.3 = 2,002 → tick 5 above 2,000 → 2,000; × 0.7 = 1,078 → tick 1 → 1,078.
        assert_eq!(
            kr_limit_prices(won(1_540)).unwrap(),
            (won(2_000), won(1_078))
        );
        assert!(kr_limit_prices(won(0)).is_err());
    }

    #[test]
    fn us_prices_use_the_cent_and_sub_dollar_grids() {
        // $10.0000 × 1.003 = $10.03 on the $0.01 grid.
        assert_eq!(
            marketable_buy_limit(MarketId::Us, usd4(100_000), 30, None).unwrap(),
            usd4(100_300)
        );
        // $10.0050 × 1.003 = $10.035015 → floor at scale 4 = $10.0350 → $0.01 grid → $10.03.
        assert_eq!(
            marketable_buy_limit(MarketId::Us, usd4(100_050), 30, None).unwrap(),
            usd4(100_300)
        );
        // $0.5000 × 1.01 = $0.5050 on the $0.0001 grid below $1.
        assert_eq!(
            marketable_buy_limit(MarketId::Us, usd4(5_000), 100, None).unwrap(),
            usd4(5_050)
        );
    }

    #[test]
    fn malformed_inputs_are_refused_not_repaired() {
        assert!(marketable_buy_limit(MarketId::Kr, won(0), 50, None).is_err());
        assert!(marketable_buy_limit(MarketId::Kr, won(-5), 50, None).is_err());
        // An upper limit off the grid is a bad input, not something to round.
        assert!(marketable_buy_limit(MarketId::Kr, won(12_000), 50, Some(won(13_005))).is_err());
        assert!(marketable_buy_limit(MarketId::Kr, won(12_000), 50, Some(won(0))).is_err());
    }
}
