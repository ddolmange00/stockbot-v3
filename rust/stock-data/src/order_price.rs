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

use stock_domain::canonical::CorporateActionKind;

use crate::adjust::resolve::ResolvedAction;
use crate::error::KernelError;
use crate::tick::{is_tick_aligned, round_to_market_tick, tick_size};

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
/// `reference`: the limit width (가격제한폭) is `reference × 30 %` truncated to the tick of the **reference
/// price's** band; the upper is `reference + width`, truncated onto the grid of its own band when it crosses
/// into a coarser one, and the lower is `reference − width` (on the grid already — every KRX tick divides the
/// next band's).
///
/// Measured: the KIS current-price fields `stck_mxpr`·`stck_llam` of ten KOSPI names on 2026-10-13
/// (`probe_price_limits` 09:30, D-5 golden below). The earlier reading — each of `reference × (1 ± 30 %)`
/// rounded onto its own band — is wrong for a lower limit whose band is finer than the reference's
/// (005930: 175,400 against KRX 175,500; 001440: 17,990 against 18,000).
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for `reference <= 0`, [`KernelError::Overflow`] when the product leaves
/// `i64`, and everything the tick table refuses.
pub fn kr_limit_prices(reference: Price) -> Result<(Price, Price), KernelError> {
    require_positive("reference", reference)?;
    let tick = tick_size(MarketId::Kr, reference)?.raw();
    let exact = reference
        .raw()
        .checked_mul(KR_DAILY_LIMIT_BPS)
        .ok_or(KernelError::Overflow)?
        .div_euclid(BPS);
    let width = exact - exact.rem_euclid(tick);
    let upper = round_to_market_tick(
        MarketId::Kr,
        Fixed::new(
            reference
                .raw()
                .checked_add(width)
                .ok_or(KernelError::Overflow)?,
            reference.scale(),
        )?,
        RoundMode::Down,
    )?;
    let lower = round_to_market_tick(
        MarketId::Kr,
        Fixed::new(reference.raw() - width, reference.scale())?,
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

/// The KRX reference price (기준가격) of a trading day, from the previous regular session's close
/// (`previous_close`, raw basis — the price that traded, never a back-adjusted one) and the resolved corporate
/// actions whose ex-date is that day (`ex_day_actions`: the instrument's [`ResolvedAction`]s with
/// `ex_date == Some(day)`, resolved as of the decision instant, so a row not yet knowable is not among them).
///
/// The one place the reference price is decided (review D-5, lead 46 2026-10-13): `plan.rs` `chase_limit`
/// (its upper-limit clamp) and the preflight band check both take [`kr_price_band`] of this value.
///
/// | action on the day | reference |
/// |---|---|
/// | none, a cash `DIVIDEND`, a `RENAME` | `previous_close` |
/// | `SPLIT`, `REVERSE_SPLIT`, `BONUS_ISSUE`, `CAPITAL_REDUCTION`, `RIGHTS` with a factor | `previous_close × price_factor`, onto the nearest tick |
/// | the same without a factor (`MISSING`, `CONFLICTED`, …) | `None` |
/// | `MERGER`, `SPINOFF`, `DELIST` | `None` — KRX sets a relisted or changed listing's reference itself |
///
/// `None` = not known: the caller states it (`upper_limit_unknown`, `PriceBandUnknown`), never a guess. A day
/// with no previous regular close (a new listing, 정리매매) has no call here at all.
///
/// `[U]` Two rules are read, not yet measured: that KRX does not move the reference for a cash dividend, and
/// that a factor's product goes to the nearest tick. The golden against KIS's `stck_sdpr` (the 09:30
/// `probe_price_limits` run, and an ex-date day when one comes) settles both.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for `previous_close <= 0`, the factor arithmetic's
/// [`KernelError::FactorOutOfRange`], and everything the tick table refuses.
pub fn kr_reference_price(
    previous_close: Price,
    ex_day_actions: &[ResolvedAction],
) -> Result<Option<Price>, KernelError> {
    require_positive("previous_close", previous_close)?;
    let mut raw = previous_close.raw();
    let scale = previous_close.scale();
    let mut moved = false;
    for action in ex_day_actions {
        match action.kind {
            CorporateActionKind::Dividend | CorporateActionKind::Rename => {}
            CorporateActionKind::Split
            | CorporateActionKind::ReverseSplit
            | CorporateActionKind::BonusIssue
            | CorporateActionKind::CapitalReduction
            | CorporateActionKind::Rights => {
                let Some(factor) = action.price_factor.filter(|_| action.status.has_factor())
                else {
                    return Ok(None);
                };
                raw = factor.apply(raw, scale, scale)?;
                moved = true;
            }
            CorporateActionKind::Merger
            | CorporateActionKind::Spinoff
            | CorporateActionKind::Delist => return Ok(None),
        }
    }
    let reference = Fixed::new(raw, scale)?;
    if !moved {
        return Ok(Some(reference));
    }
    require_positive("reference", reference)?;
    Ok(Some(round_to_market_tick(
        MarketId::Kr,
        reference,
        RoundMode::Nearest,
    )?))
}

/// The day's (상한가, 하한가) from its reference price ([`kr_reference_price`]); `None` when the reference is
/// not known.
///
/// # Errors
///
/// As [`kr_limit_prices`].
pub fn kr_price_band(reference: Option<Price>) -> Result<Option<(Price, Price)>, KernelError> {
    reference.map(kr_limit_prices).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adjust::ratio::Ratio;
    use crate::adjust::resolve::FactorStatus;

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

    /// D-5 golden: KIS `FHKST01010100` (`stck_sdpr` 기준가, `stck_mxpr` 상한가, `stck_llam` 하한가) of ten
    /// KOSPI names on 2026-10-13 09:30 KST (`probe_price_limits`,
    /// `data/state/logs/probe_price_limits/20261013T003001Z.jsonl`). Every pair is KRX's own.
    #[test]
    fn kr_limit_prices_match_krx_on_2026_10_13() {
        const KRX: [(&str, i64, i64, i64); 10] = [
            ("005930", 250_500, 325_500, 175_500),
            ("000660", 1_605_000, 2_086_000, 1_124_000),
            ("035720", 32_000, 41_600, 22_400),
            ("005490", 299_000, 388_500, 209_500),
            ("034020", 71_500, 92_900, 50_100),
            ("003490", 31_100, 40_400, 21_800),
            ("010140", 18_010, 23_400, 12_610),
            ("000880", 109_300, 142_000, 76_600),
            ("001440", 25_700, 33_400, 18_000),
            ("006400", 561_000, 729_000, 393_000),
        ];
        for (code, reference, upper, lower) in KRX {
            assert_eq!(
                kr_limit_prices(won(reference)).unwrap(),
                (won(upper), won(lower)),
                "{code}"
            );
        }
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

    fn action(
        kind: CorporateActionKind,
        factor: Option<(i128, i128)>,
        status: FactorStatus,
    ) -> ResolvedAction {
        ResolvedAction {
            instrument_id: "KR-0000000001".to_string(),
            kind,
            ex_date: Some(20_741),
            ex_date_derived: false,
            record_date: None,
            price_factor: factor.map(|(num, den)| Ratio::new(num, den).unwrap()),
            status,
            sources: vec!["test".to_string()],
            rows: Vec::new(),
            cum_close: None,
            immaterial: Vec::new(),
            held: Vec::new(),
        }
    }

    #[test]
    fn the_reference_is_the_previous_close_unless_a_factor_moves_it() {
        assert_eq!(
            kr_reference_price(won(71_500), &[]).unwrap(),
            Some(won(71_500))
        );
        let dividend = action(
            CorporateActionKind::Dividend,
            Some((99, 100)),
            FactorStatus::SingleSource,
        );
        assert_eq!(
            kr_reference_price(won(71_500), &[dividend]).unwrap(),
            Some(won(71_500))
        );
        // 1:5 split: 71,500 / 5 = 14,300 (10-won band).
        let split = action(
            CorporateActionKind::Split,
            Some((1, 5)),
            FactorStatus::SingleSource,
        );
        assert_eq!(
            kr_reference_price(won(71_500), &[split]).unwrap(),
            Some(won(14_300))
        );
        // 5:1 consolidation: 71,500 × 5 = 357,500 (500-won band).
        let merge = action(
            CorporateActionKind::ReverseSplit,
            Some((5, 1)),
            FactorStatus::SingleSource,
        );
        assert_eq!(
            kr_reference_price(won(71_500), &[merge]).unwrap(),
            Some(won(357_500))
        );
        // A bonus issue of 0.5 new per share: 10,000 × 2/3 = 6,666.67 -> 6,667 -> the 10-won grid -> 6,670.
        let bonus = action(
            CorporateActionKind::BonusIssue,
            Some((2, 3)),
            FactorStatus::Agreed {
                within_tolerance: false,
            },
        );
        assert_eq!(
            kr_reference_price(won(10_000), &[bonus]).unwrap(),
            Some(won(6_670))
        );
    }

    #[test]
    fn an_unknown_reference_is_none_never_the_previous_close() {
        let unfactored = action(
            CorporateActionKind::Split,
            None,
            FactorStatus::Missing {
                reason: "ratio".to_string(),
            },
        );
        assert_eq!(
            kr_reference_price(won(71_500), &[unfactored]).unwrap(),
            None
        );
        let merger = action(
            CorporateActionKind::Merger,
            None,
            FactorStatus::Unsupported {
                reason: "x".to_string(),
            },
        );
        assert_eq!(kr_reference_price(won(71_500), &[merger]).unwrap(), None);
        assert_eq!(kr_price_band(None).unwrap(), None);
        assert_eq!(
            kr_price_band(Some(won(71_500))).unwrap(),
            Some((won(92_900), won(50_100)))
        );
        assert!(kr_reference_price(won(0), &[]).is_err());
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
