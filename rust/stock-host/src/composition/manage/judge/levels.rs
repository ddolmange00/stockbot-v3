//! The level functions a held lot's raise names (design §7-2, the catalogue's `[[level]]`): one
//! `match` arm per name, each the price the stop would go to, before its tick alignment and
//! before it is put on the lot's price scale (the caller's) — the judgment layer's
//! `RaiseContext::level`. A level that cannot be priced is `None`: the raise is dropped
//! (`LEVEL_UNKNOWN`).

use stock_domain::numeric::Price;
use stock_position::policies::align_stop;
use stock_position::policies::ladder::{breakeven_level, structure_level};
use stock_strategy::lifecycle::BRK_PB_BAND_ATR_PPM;
use stock_strategy::playbook::pm::{Invalidation, MovingAverage, PYRAMID_PULLBACK_STOP_ATR_PPM};

use super::FeatureRow;
use super::bar::EMPTY_LADDER_FACTS;
use super::lot::LotCtx;

/// The price of level `name` for the lot of `c` (module doc).
pub(super) fn level(name: &str, c: &LotCtx<'_>, row: &FeatureRow<'_>) -> Option<Price> {
    let scale = c.lot.state.avg_price().scale();
    match name {
        // V4 stages 1 / 1': the average plus the round trip, rounded up. A playbook lot has no
        // MFE break-even any more (FLOW-1018 §1-6): its raise is the support-confirmed one below.
        "breakeven" => breakeven_level(c.lot.state.avg_price(), c.v4()?.breakeven_cost).ok(),
        // FLOW-1018 §1-6: the support-confirmed raise ([`protected_zone_level`]).
        "protected_zone_lo_less_cushion" => protected_zone_level(c),
        // FLOW-1018 §1-7: the TP1 guard's line; the overheat tighten.
        "tp1_guard_line" => tp1_guard_line(c.lot),
        "overheat_tighten_level" => overheat_tighten_level(c),
        "absorb_x_less_cushion" => absorb_floor(c),
        // FIX-1025 H6: the pullback-low pyramid's stop ([`pyramid_pullback_stop`]).
        "pyramid_pullback_stop" => pyramid_pullback_stop(c, row),
        // FLOW-1018 §1-7 '구현 10-18 — 프로필': the swing trail, the day break-even, a swing
        // breakout's floor.
        "d1_hl_less_cushion" => swing_trail(c),
        "true_breakeven" => true_breakeven_level(c),
        "band_floor_less_cushion" => band_floor(c.lot),
        // G2 strategy audit L2: the low of the day lot's latest intraday climax bar.
        "day_climax_low" => c
            .lot
            .memory
            .day_climax
            .as_ref()
            .map(|climax| climax.low)
            .filter(|low| low.scale() == scale),
        // V4 stage 2: the daily higher low less its cushion in D1 ATR.
        "hl_less_cushion" => {
            let facts = c.bar?.ladder.unwrap_or(EMPTY_LADDER_FACTS);
            let raw = structure_level(&facts, &c.v4()?).ok()??;
            Price::new(raw, scale).ok()
        }
        // A playbook variant's switch MA: the feature layer's D1 EMA of its period.
        "d1_ema_switch" => {
            let playbook = c.bar?.playbook.as_ref()?;
            let column = match playbook.params.switch_ma? {
                MovingAverage::D1Ema(10) => "ema10_d1",
                MovingAverage::D1Ema(21) => "ema21_d1",
                MovingAverage::D1Ema(_) => return None,
            };
            row.number(column)
        }
        // A playbook variant's trail: the feature layer's latest confirmed swing low since the
        // fill on the trail's timeframe.
        "trail_swing_low" => row.number("trail_swing_low"),
        // PB-MOM after its first session: that session's structure low, as frozen.
        "mom_day_low" => c.lot.memory.mom_day_low.filter(|low| low.scale() == scale),
        // A zone breakout's H': X' as the breakout left it less the entry's cushion; none at or
        // under zero.
        "h_prime" => {
            let x = c.lot.memory.entry_structure_lo?;
            let h = x.raw().saturating_sub(c.lot.memory.zone.as_ref()?.cushion);
            (h > 0).then(|| Price::new(h, x.scale()).ok()).flatten()
        }
        // A weak rejection's trail: the latest confirmed M15 swing low since the fill.
        // PB-BRK B2: the breakout band's floor `pivot − ⌈0.5 D1 ATR⌉ − (X − H)` (`invalid::brk_b2`),
        // frozen when B2 first holds; none at or under zero.
        "brk_b2_raise" => match c.invalid_raise_or_taken(Invalidation::BrkB2) {
            (Some(frozen), _) => Some(frozen),
            (None, true) => None,
            (None, false) => {
                let pivot = c.lot.memory.breakout?.pivot;
                brk_b2_floor(pivot, c.bar?.ladder?.daily_atr?, c.cushion()?)
            }
        },
        // PB-REV R2: the spring's low `X` as it stands, frozen when R2 first holds.
        "rev_r2_raise" => match c.invalid_raise_or_taken(Invalidation::RevR2) {
            (Some(frozen), _) => Some(frozen),
            (None, true) => None,
            (None, false) => c.lot.memory.entry_structure_lo,
        },
        // PB-MOM: the low of the M1 bar the entry filled in, as frozen — on the freeze event the
        // feature layer's reading of it.
        "entry_bar_low" => c
            .lot
            .memory
            .invalid
            .as_ref()
            .and_then(|memory| memory.entry_bar_low)
            .or_else(|| row.number("fill_bar_low")),
        // PB-EVT: the gap's midpoint, as frozen — on the freeze event the feature layer's.
        "gap_mid" => c
            .lot
            .memory
            .invalid
            .as_ref()
            .and_then(|memory| memory.gap_mid)
            .or_else(|| row.number("gap_midpoint")),
        _ => None,
    }
}

/// FIX-1025 H6 (정민님 O16): the pullback-low pyramid's stop (pm `b5_pb`) — the feature layer's D1
/// pullback low less ⌊[`PYRAMID_PULLBACK_STOP_ATR_PPM`] × the D1 ATR14⌋, on the market's tick grid
/// down (as the raise aligns it); none without either, off the lot's scale, or at or under zero.
pub(super) fn pyramid_pullback_stop(c: &LotCtx<'_>, row: &FeatureRow<'_>) -> Option<Price> {
    let scale = c.lot.state.avg_price().scale();
    let low = row.number("pullback_low_d1")?;
    let atr = row.number("atr_14")?;
    if low.scale() != scale || atr.scale() != scale {
        return None;
    }
    let cushion = i128::from(atr.raw()) * i128::from(PYRAMID_PULLBACK_STOP_ATR_PPM) / 1_000_000;
    let level = i64::try_from(i128::from(low.raw()) - cushion).ok()?;
    if level <= 0 {
        return None;
    }
    align_stop(c.lot.market(), Price::new(level, scale).ok()?).ok()
}

/// FLOW-1018 §1-6: the support-confirmed raise (`manage::protected_raise` — the zone breakout's
/// `X′` over the protected zone's low less the entry's cushion, the package's `X` buffer); none
/// without an open zone (`ProtectedZone::open`), a cushion, or at or under zero.
pub(super) fn protected_zone_level(c: &LotCtx<'_>) -> Option<Price> {
    let zone = c
        .lot
        .memory
        .protected_zone
        .as_ref()
        .filter(|zone| zone.open())?;
    let buffer = c
        .package
        .invalidation
        .map_or(0, |policy| i64::from(policy.buffer_bps));
    super::super::protected_raise(c.lot, zone, buffer)
}

/// FLOW-1018 §1-7 '구현 10-18 — 프로필' (swing): the D1 confirmed higher low since the fill less
/// ⌈0.3 D1 ATR14⌉ (`playbook::profile::swing_trail_level` over the bar's `ladder_facts`); none
/// without either.
pub(super) fn swing_trail(c: &LotCtx<'_>) -> Option<Price> {
    let facts = c.bar?.ladder?;
    stock_strategy::playbook::profile::swing_trail_level(facts.daily_higher_low?, facts.daily_atr?)
}

/// FLOW-1018 §1-7 '프로필' (day): the average plus the round trip a true break-even keeps, up on
/// the market's tick grid — a stop aligned down from it is still at or over the line
/// (`true_breakeven_done` then holds); none for a lot that is no playbook lot on this bar.
fn true_breakeven_level(c: &LotCtx<'_>) -> Option<Price> {
    let line = c.true_breakeven_line().ok()??;
    let scale = c.lot.state.avg_price().scale();
    let exact = Price::new(i64::try_from(line).ok()?, scale).ok()?;
    stock_data::tick::round_to_market_tick(
        c.lot.market(),
        exact,
        stock_domain::numeric::RoundMode::Up,
    )
    .ok()
}

/// FLOW-1018 §1-7 '프로필' (swing): a strong band broken out of, confirmed — the floor just under
/// it (`manage/profile.rs` `BandMemory::breakout_floor`), on the lot's scale.
pub(super) fn band_floor(lot: &super::super::ManagedLot) -> Option<Price> {
    let scale = lot.state.avg_price().scale();
    lot.memory
        .band
        .as_ref()?
        .breakout_floor
        .filter(|floor| floor.scale() == scale)
}

/// FLOW-1018 §1-7: the TP1 guard's line, `TP1 − ⌈0.3·D⌉` (`playbook::tp1::split_line`) over the
/// lot's TP1 and the D1 ATR frozen at entry; none before the lines are drawn.
pub(super) fn tp1_guard_line(lot: &super::super::ManagedLot) -> Option<Price> {
    let tp1 = lot.memory.tp.as_ref()?.tp1?;
    let d = lot.memory.atr_at_entry?;
    stock_strategy::playbook::tp1::split_line(tp1, d)
}

/// FLOW-1018 §1-7 (G-8, STRATEGY §7-1 step 3): the overheat tighten — the prior completed D1
/// low or the last confirmed intraday low since the entry (`LadderFacts::intraday_low`, the
/// ladder's intraday timeframe), the higher, less the entry's cushion; none without either low,
/// a cushion, or at or under zero.
/// FLOW-1018 §1-5 rule 4: the absorption reclaim's floor — the fired F4 setup's invalidation
/// (`BarFacts::absorb_x`) less the cushion, down on the market's tick grid (G2 audit MED 4: the
/// raise lands on it, the reducer's floor check holds); none at or under zero or off the lot's
/// scale.
pub(super) fn absorb_floor(c: &LotCtx<'_>) -> Option<Price> {
    let x = c.bar?.absorb_x?;
    if x.scale() != c.lot.state.avg_price().scale() {
        return None;
    }
    let level = x.raw().checked_sub(c.cushion()?)?;
    if level <= 0 {
        return None;
    }
    let exact = Price::new(level, x.scale()).ok()?;
    stock_data::tick::round_to_market_tick(
        c.lot.market(),
        exact,
        stock_domain::numeric::RoundMode::Down,
    )
    .ok()
    .filter(|floor| floor.raw() > 0)
}

pub(super) fn overheat_tighten_level(c: &LotCtx<'_>) -> Option<Price> {
    let bar = c.bar?;
    let scale = c.lot.state.avg_price().scale();
    let lows = [
        bar.prior_d1_low,
        bar.ladder.and_then(|facts| facts.intraday_low),
    ];
    let base = lows
        .into_iter()
        .flatten()
        .filter(|low| low.scale() == scale)
        .max_by_key(|low| low.raw())?;
    let level = base.raw().checked_sub(c.cushion()?)?;
    (level > 0).then(|| Price::new(level, scale).ok()).flatten()
}

/// PB-BRK B2's raise (`invalid::brk_b2`): the breakout band's floor `pivot − ⌈ATR ×
/// BRK_PB_BAND_ATR_PPM / 10⁶⌉ − cushion`; none at or under zero.
fn brk_b2_floor(pivot: Price, atr: Price, cushion: i64) -> Option<Price> {
    let band =
        (i128::from(atr.raw()) * i128::from(BRK_PB_BAND_ATR_PPM) + 999_999).div_euclid(1_000_000);
    let floor = i128::from(pivot.raw()) - band - i128::from(cushion);
    i64::try_from(floor)
        .ok()
        .filter(|floor| *floor > 0)
        .and_then(|floor| Price::new(floor, pivot.scale()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    /// The host's `invalid.rs` `brk_b2_raises_to_the_band_floor_without_follow_through` level:
    /// pivot 10,000, ATR 100, cushion 120 — 10,000 − ⌈50⌉ − 120 = 9,830; a floor at or under
    /// zero raises nothing. (The condition itself is 8f's `brk_b2_fires_without_follow_through`.)
    #[test]
    fn brk_b2_raises_to_the_band_floor_less_the_cushion() {
        assert_eq!(brk_b2_floor(p(10_000), p(100), 120), Some(p(9_830)));
        assert_eq!(
            brk_b2_floor(p(10_000), p(101), 120),
            Some(p(9_829)),
            "ceil(50.5)"
        );
        assert_eq!(brk_b2_floor(p(100), p(100), 50), None);
    }
}
