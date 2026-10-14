//! The level functions a held lot's raise names (design §7-2, the catalogue's `[[level]]`): one
//! `match` arm per name, each the price the stop would go to, before its tick alignment and
//! before it is put on the lot's price scale (the caller's) — the judgment layer's
//! `RaiseContext::level`. A level that cannot be priced is `None`: the raise is dropped
//! (`LEVEL_UNKNOWN`).

use stock_domain::numeric::Price;
use stock_position::policies::ladder::{breakeven_level, structure_level};
use stock_strategy::playbook::pm::MovingAverage;

use super::FeatureRow;
use super::bar::EMPTY_LADDER_FACTS;
use super::lot::LotCtx;

/// The price of level `name` for the lot of `c` (module doc).
pub(super) fn level(name: &str, c: &LotCtx<'_>, row: &FeatureRow<'_>) -> Option<Price> {
    let scale = c.lot.state.avg_price().scale();
    match name {
        // V4 stages 1 / 1': the average plus the round trip, rounded up; a playbook variant's:
        // the average plus its cost in bp, rounded down (pm::raise).
        "breakeven" => match c.bar.and_then(|bar| bar.playbook.as_ref()) {
            Some(playbook) => {
                let average = i128::from(c.lot.state.avg_price().raw());
                let raw = average + average * i128::from(playbook.breakeven_cost_bps) / 10_000;
                Price::new(i64::try_from(raw).ok()?, scale).ok()
            }
            None => breakeven_level(c.lot.state.avg_price(), c.v4()?.breakeven_cost).ok(),
        },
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
        "m15_swing_low_since_fill" => c.bar?.zone.trail,
        _ => None,
    }
}
