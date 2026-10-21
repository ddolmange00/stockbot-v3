//! A fast fall toward a resting entry re-prices its leg 1 to a better place (`plan/FIX-1021.md`
//! §2-3, 정민님 2026-10-21 O4: "하락 가속화 되는 중인 거 같다 싶으면 좀 더 좋은 자리로 기다렸다가
//! 매수 … 15분봉 3개를 쳐 보면 45분 뒤에나 매수가 되는건데 그러면 또 다 놓치지"). It replaces the T4
//! entry hold (`setup_hold`: three falling M15 closes and the session RVOL, then the leg-1 order
//! withdrawn), which waited 45 to 60 minutes and cancelled the order the scenario had placed.
//!
//! The ladder's legs 2 and 3 already rest at the structure levels under `E`, so a deeper fill
//! needs no wait. What this adds protects leg 1 only: judged on each live trade print, with no
//! bar count (the verdict's delay is one print), when
//!
//! 1. the print is over leg 1's limit (the order has not been reached) and within `E + 1 ATR`;
//! 2. over the last `accel_window_s` seconds the price fell at least `accel_drop_atr` ATR (the
//!    window's highest print less this one);
//! 3. that window's turnover (`Σ price × shares` of its prints) is at least `accel_turnover_x`
//!    times the same time of day's average turnover over a window as long,
//!
//! leg 1 is re-priced to the next structure under it (`structures_below`, nearest first — the
//! first one under leg 1's limit), else to `E − ⌊ATR / 2⌋`, floored onto the market's tick grid.
//! The re-price keeps leg 1's shares, so the plan's total risk only shrinks (every leg's
//! `(price − H) × shares` stays or falls: the frozen 1R holds), and the ladder's invariants hold —
//! quantities as planned, prices strictly descending (the new price is over leg 2's and under the
//! old one), one order per rung (the same leg, amended). A target at or under `X`, at or under leg
//! 2, or not under the old limit is no re-price: the next candidate is tried, then nothing.
//!
//! **Unknown is no re-price.** No print, no average turnover for the time of day, a window with
//! no turnover, prices on another scale: the order stays where the scenario put it — a re-price is
//! an improvement, never something a gap is allowed to force.
//!
//! The three values are the package's `[entry] accel_drop_atr` · `accel_window_s` ·
//! `accel_turnover_x` (`stock_strategy::ir::EntryAccel`, every one `[U]`: 1.0 · 300 · 3.0 at
//! FIX-1021). Pure: no clock, no I/O — the planner hands the prints, the average and the plan in,
//! and amends the order the answer names.

use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, Qty, RoundMode};
use stock_strategy::ir::EntryAccel;

const NS_PER_SECOND: i64 = 1_000_000_000;
const PPM: i128 = 1_000_000;

/// One live trade print of the instrument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Print {
    /// When it traded, UTC ns.
    pub at_ns: i64,
    /// Its price, on the instrument's price scale.
    pub price: Price,
    /// Its shares.
    pub shares: i64,
}

/// The resting entry a re-price may move, as the plan froze it.
#[derive(Clone, Copy, Debug)]
pub struct AccelEntry<'a> {
    /// The instrument's market (its tick grid).
    pub market: MarketId,
    /// The scenario's `E`.
    pub entry: Price,
    /// The scenario's `X`: no leg rests at or under it.
    pub invalidation: Price,
    /// The scenario's D1 ATR as a price delta, on `E`'s scale.
    pub atr: Price,
    /// Leg 1's limit as it rests now (the entry order's price; `E` until a re-price moved it).
    pub leg1_price: Price,
    /// Leg 1's shares (kept by a re-price).
    pub leg1_shares: Qty,
    /// The plan's lower legs' limits (leg 2, leg 3), highest first.
    pub legs_below: &'a [Price],
    /// The confirmed structure levels under `E`, nearest first
    /// (`stock_data::structure::build_structures_below(levels, Some(E), None)`).
    pub structures_below: &'a [Price],
}

/// The tape the verdict reads.
#[derive(Clone, Copy, Debug)]
pub struct AccelTape<'a> {
    /// The instrument's live prints, oldest first, through `now_ns`.
    pub prints: &'a [Print],
    /// The decision instant, UTC ns: the latest print's instant at the latest.
    pub now_ns: i64,
    /// The same time of day's average turnover over one window (`accel_window_s` seconds), in
    /// the market's money at any scale; `None` = not known.
    pub tod_turnover: Option<Fixed>,
}

/// Where a re-price put leg 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepriceBasis {
    /// The next structure level under the old limit.
    Structure,
    /// No usable structure: `E − ⌊ATR / 2⌋`.
    HalfAtr,
}

/// Leg 1 re-priced: the order the planner amends (the same leg, one order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepricedLeg {
    /// The limit it rested at.
    pub from: Price,
    /// Its new limit, on the tick grid.
    pub price: Price,
    /// Its shares, unchanged.
    pub shares: Qty,
    /// Where the new limit came from.
    pub basis: RepriceBasis,
    /// The window's fall (its highest print less the latest), on the price scale.
    pub fall: Price,
    /// The window's turnover over the time of day's average, ppm.
    pub turnover_ppm: i64,
}

/// The re-price of leg 1 on the latest print (module doc), or `None`: no acceleration, a target
/// that would break the ladder, or something unknown.
pub fn accel_reprice(
    entry: &AccelEntry<'_>,
    tape: &AccelTape<'_>,
    accel: &EntryAccel,
) -> Option<RepricedLeg> {
    let scale = entry.entry.scale();
    let on_scale = |price: Price| (price.scale() == scale).then(|| i128::from(price.raw()));
    let e = on_scale(entry.entry)?;
    let x = on_scale(entry.invalidation)?;
    let atr = on_scale(entry.atr)?;
    let leg1 = on_scale(entry.leg1_price)?;
    let leg2 = match entry.legs_below.first() {
        Some(price) => Some(on_scale(*price)?),
        None => None,
    };
    let latest = tape.prints.last()?;
    let last = on_scale(latest.price)?;
    // 1. Over leg 1's limit and within E + 1 ATR.
    if atr <= 0 || last <= leg1 || last > e + atr {
        return None;
    }
    // 2. The window's fall.
    let window_ns = i64::from(accel.window_s).checked_mul(NS_PER_SECOND)?;
    let since = tape.now_ns.checked_sub(window_ns)?;
    let window = &tape.prints[tape.prints.partition_point(|print| print.at_ns <= since)..];
    let mut high = last;
    let mut turnover: i128 = 0;
    for print in window {
        let price = on_scale(print.price)?;
        high = high.max(price);
        turnover = turnover.checked_add(price.checked_mul(i128::from(print.shares))?)?;
    }
    let fall = high - last;
    if fall * PPM < i128::from(accel.drop_atr_ppm) * atr {
        return None;
    }
    // 3. The window's turnover against the time of day's.
    let (turnover, average) = common(turnover, scale, tape.tod_turnover?)?;
    if average <= 0 || turnover <= 0 {
        return None;
    }
    let turnover_ppm = turnover.checked_mul(PPM)? / average;
    if turnover_ppm < i128::from(accel.turnover_x_ppm) {
        return None;
    }
    // The target: the next structure under leg 1, else E − ⌊ATR / 2⌋.
    let structure = entry
        .structures_below
        .iter()
        .find_map(|level| on_scale(*level).filter(|level| *level < leg1));
    let candidates = [
        structure.map(|level| (level, RepriceBasis::Structure)),
        Some((e - atr / 2, RepriceBasis::HalfAtr)),
    ];
    let (price, basis) = candidates
        .into_iter()
        .flatten()
        .find_map(|(target, basis)| {
            let raw = i64::try_from(target).ok()?;
            let price = stock_data::tick::round_to_market_tick(
                entry.market,
                Price::new(raw, scale).ok()?,
                RoundMode::Down,
            )
            .ok()?;
            let rounded = i128::from(price.raw());
            let fits = rounded > x && rounded < leg1 && leg2.is_none_or(|leg2| rounded > leg2);
            fits.then_some((price, basis))
        })?;
    Some(RepricedLeg {
        from: entry.leg1_price,
        price,
        shares: entry.leg1_shares,
        basis,
        fall: Price::new(i64::try_from(fall).ok()?, scale).ok()?,
        turnover_ppm: i64::try_from(turnover_ppm).ok()?,
    })
}

/// `turnover` (at `scale`) and `average` as integers at their common, larger scale.
fn common(turnover: i128, scale: u8, average: Fixed) -> Option<(i128, i128)> {
    let to = scale.max(average.scale());
    Some((
        widen(turnover, scale, to)?,
        widen(i128::from(average.raw()), average.scale(), to)?,
    ))
}

/// `value` at scale `from` re-expressed at `to` (`>= from`), exactly.
fn widen(value: i128, from: u8, to: u8) -> Option<i128> {
    value.checked_mul(10_i128.checked_pow(u32::from(to.checked_sub(from)?))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: i64 = NS_PER_SECOND;
    const NOW: i64 = 1_000_000 * SEC;

    fn won(raw: i64) -> Price {
        Price::new(raw, 0).expect("won")
    }

    /// Default accel: 1.0 ATR in 300 s on 3.0× the time of day's turnover.
    fn accel() -> EntryAccel {
        EntryAccel {
            drop_atr_ppm: 1_000_000,
            window_s: 300,
            turnover_x_ppm: 3_000_000,
        }
    }

    /// E 10,000, X 9,500, ATR 400; leg 1 at E for 30 shares, legs 2 and 3 at 9,700 and 9,600.
    fn plan<'a>(structures: &'a [Price], below: &'a [Price]) -> AccelEntry<'a> {
        AccelEntry {
            market: MarketId::Kr,
            entry: won(10_000),
            invalidation: won(9_500),
            atr: won(400),
            leg1_price: won(10_000),
            leg1_shares: Qty::new(30, 0).expect("shares"),
            legs_below: below,
            structures_below: structures,
        }
    }

    /// A fall from `from` to `to` over the last four minutes, `shares` per print.
    fn falling(from: i64, to: i64, shares: i64) -> Vec<Print> {
        (0..=4)
            .map(|minute| Print {
                at_ns: NOW - (4 - minute) * 60 * SEC,
                price: won(from - (from - to) * minute / 4),
                shares,
            })
            .collect()
    }

    /// The window's turnover at `shares` per print over `falling(10_500, 10_020)`'s five prints.
    fn turnover(shares: i64) -> i64 {
        falling(10_500, 10_020, shares)
            .iter()
            .map(|print| print.price.raw() * print.shares)
            .sum()
    }

    fn tape(prints: &[Print], average: i64) -> AccelTape<'_> {
        AccelTape {
            prints,
            now_ns: NOW,
            tod_turnover: Some(won(average)),
        }
    }

    /// The ladder's risk at H 9,300: Σ shares × (price − H).
    fn risk(legs: &[(i64, i64)]) -> i64 {
        legs.iter()
            .map(|(price, shares)| shares * (price - 9_300))
            .sum()
    }

    /// FIX-1021 §3 A5 test 1: five minutes −1.2 ATR (10,500 → 10,020, 480 = 1.2 × 400) on four
    /// times the time of day's turnover re-price leg 1 to `structures_below[0]` (9,850), its 30
    /// shares kept, the ladder still strictly descending and its risk no larger.
    #[test]
    fn a_fast_fall_on_heavy_turnover_moves_leg_1_to_the_next_structure() {
        let prints = falling(10_500, 10_020, 100);
        let window = turnover(100);
        let structures = [won(9_850), won(9_700)];
        let below = [won(9_700), won(9_600)];
        let got = accel_reprice(
            &plan(&structures, &below),
            &tape(&prints, window / 4),
            &accel(),
        )
        .expect("re-priced");
        assert_eq!(got.price, won(9_850));
        assert_eq!(got.from, won(10_000));
        assert_eq!(got.shares, Qty::new(30, 0).expect("shares"));
        assert_eq!(got.basis, RepriceBasis::Structure);
        assert_eq!(got.fall, won(480));
        assert_eq!(got.turnover_ppm, 4_000_000);
        let ladder = [got.price, below[0], below[1]];
        assert!(ladder.windows(2).all(|pair| pair[0].raw() > pair[1].raw()));
        assert!(
            risk(&[(9_850, 30), (9_700, 30), (9_600, 30)])
                <= risk(&[(10_000, 30), (9_700, 30), (9_600, 30)])
        );
    }

    /// FIX-1021 §3 A5 test 2: the same fall on 1.5× the time of day's turnover is no re-price.
    #[test]
    fn the_same_fall_on_ordinary_turnover_moves_nothing() {
        let prints = falling(10_500, 10_020, 100);
        let window = turnover(100);
        let structures = [won(9_850)];
        let got = accel_reprice(
            &plan(&structures, &[won(9_700)]),
            &tape(&prints, window * 2 / 3),
            &accel(),
        );
        assert_eq!(got, None);
    }

    /// No structure under leg 1 over leg 2 (9,750 is at leg 2's 9,750): `E − ⌊ATR / 2⌋` = 9,800;
    /// no leg 2 at all and no structure: the same.
    #[test]
    fn without_a_usable_structure_leg_1_goes_half_an_atr_under_e() {
        let prints = falling(10_500, 10_020, 100);
        let window = turnover(100);
        let structures = [won(9_750)];
        let below = [won(9_750)];
        let got = accel_reprice(
            &plan(&structures, &below),
            &tape(&prints, window / 4),
            &accel(),
        )
        .expect("re-priced");
        assert_eq!((got.price, got.basis), (won(9_800), RepriceBasis::HalfAtr));
        let got = accel_reprice(&plan(&[], &[]), &tape(&prints, window / 4), &accel())
            .expect("re-priced");
        assert_eq!((got.price, got.basis), (won(9_800), RepriceBasis::HalfAtr));
        // Leg 2 at 9,800 or over leaves no place between: nothing moves.
        let crowded = [won(9_800)];
        assert_eq!(
            accel_reprice(
                &plan(&structures, &crowded),
                &tape(&prints, window / 4),
                &accel()
            ),
            None
        );
    }

    /// The target is floored onto the KRX grid (10 won at 9,8xx): 9,857 → 9,850.
    #[test]
    fn the_new_limit_is_on_the_tick_grid() {
        let prints = falling(10_500, 10_020, 100);
        let structures = [won(9_857)];
        let got = accel_reprice(
            &plan(&structures, &[won(9_700)]),
            &tape(&prints, turnover(100) / 4),
            &accel(),
        )
        .expect("re-priced");
        assert_eq!(got.price, won(9_850));
    }

    /// Outside the zone (over E + 1 ATR = 10,400), a fall too small (0.9 ATR), a fall older than
    /// the window, a print at leg 1's limit, an unknown time-of-day average: nothing moves.
    #[test]
    fn no_acceleration_or_an_unknown_moves_nothing() {
        let structures = [won(9_850)];
        let below = [won(9_700)];
        let entry = plan(&structures, &below);
        let average = turnover(100) / 4;
        let none = |prints: &[Print], average: Option<Fixed>| {
            accel_reprice(
                &entry,
                &AccelTape {
                    prints,
                    now_ns: NOW,
                    tod_turnover: average,
                },
                &accel(),
            )
        };
        assert_eq!(
            none(&falling(11_000, 10_410, 100), Some(won(average))),
            None
        );
        assert_eq!(
            none(&falling(10_380, 10_021, 100), Some(won(average))),
            None
        );
        let mut old = falling(10_500, 10_020, 100);
        old[0].at_ns = NOW - 400 * SEC;
        old[1].at_ns = NOW - 350 * SEC;
        assert_eq!(
            none(&old, Some(won(average))),
            None,
            "10,500 left the window"
        );
        assert_eq!(
            none(&falling(10_500, 10_000, 100), Some(won(average))),
            None
        );
        assert_eq!(none(&falling(10_500, 10_020, 100), None), None);
        assert_eq!(none(&[], Some(won(average))), None);
    }
}
