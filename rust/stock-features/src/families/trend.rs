//! The D1 EMAs the position management reads: `ema20_d1` (the V4 overheat line's base,
//! `stock-position` ladder policy), `ema10_d1` and `ema21_d1` (the PM variants' switch lines —
//! BRK's EMA10, PULL's EMA21, `stock_strategy::playbook::pm`), `ema50_d1` (FIX-1025 H6: the
//! pyramid's trend, EMA20 over EMA50 and the close over EMA50).
//!
//! The EMA of the completed D1 closes a decision may read, to the latest
//! (`stock_data::indicators::ema_series`: the simple mean of the first `window` closes as the seed,
//! `α = 2 / (window + 1)`), at the bars' price scale rounded as the host's `to_price` — the host's
//! `manage.rs` `ladder_facts`, one implementation. The value depends on the lane's depth (the
//! whole readable D1 lane is read, as the host reads it).

use stock_data::indicators::ema_series;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::Price;

use super::{Cell, Ctx, Value, price_of, undefined, unreadable, warmup};
use crate::anchors::Subject;

/// The D1 EMA of `window` closes, as `feature`.
fn ema_d1(ctx: &Ctx<'_>, subject: &Subject, window: usize, feature: &str) -> Cell {
    let lane = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    if lane.len() < window {
        return Err(warmup(feature, lane.len(), window));
    }
    let closes: Vec<Price> = lane.iter().map(|(bar, _)| bar.close()).collect();
    let values = ema_series(&closes, window).map_err(|_| unreadable("bars_d1"))?;
    let scale = lane
        .last()
        .map_or(subject.market.price_scale(), |(bar, _)| bar.price_scale());
    match values.last().copied().flatten() {
        Some(value) => price_of(value, scale)
            .map(Value::Number)
            .ok_or_else(|| undefined(feature, "out_of_range")),
        None => Err(undefined(feature, "not_positive")),
    }
}

/// `ema10_d1` (module doc).
pub(super) fn ema10_d1(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    ema_d1(ctx, subject, 10, "ema10_d1")
}

/// `ema20_d1` (module doc).
pub(super) fn ema20_d1(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    ema_d1(ctx, subject, 20, "ema20_d1")
}

/// `ema21_d1` (module doc).
pub(super) fn ema21_d1(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    ema_d1(ctx, subject, 21, "ema21_d1")
}

/// `ema50_d1` (module doc).
pub(super) fn ema50_d1(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    ema_d1(ctx, subject, 50, "ema50_d1")
}

#[cfg(test)]
mod tests {
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_strategy::eval::Column;

    use super::super::fixtures::{DAY, bar, flat_days, lot};
    use crate::{AsOf, FeatureLayer, Sources};

    fn emas(days: usize, at: i64) -> Vec<Result<i64, String>> {
        let mut d1 = flat_days(days, 10_000);
        let last = d1.len() - 1;
        let ts = i64::try_from(last).expect("i") * DAY;
        d1[last].0 = bar(ts, 10_000, 10_250, 10_000, 10_210, 10);
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
        let names = ["ema10_d1", "ema20_d1", "ema21_d1"];
        let (columns, causes) = FeatureLayer::new(sources)
            .subject_columns(&names, &[lot(0)], AsOf::at(at))
            .expect("supply");
        columns
            .iter()
            .map(|(name, column)| match column {
                Column::Number(values) => values[0]
                    .map(|v| v.raw())
                    .ok_or_else(|| causes[&(name.clone(), 0)].clone()),
                _ => panic!("{name} is a number column"),
            })
            .collect()
    }

    /// Flat closes seed each EMA at 10,000; the last close 10,210 moves it by α × 210: EMA10 by
    /// 2/11 (10,038.2 → 10,038), EMA20 by 2/21 (10,020), EMA21 by 1/11 (10,019.1 → 10,019). Fifteen
    /// bars are a warmup for the 20 and 21.
    #[test]
    fn the_d1_emas_are_the_kernels_series_to_the_latest_close() {
        assert_eq!(emas(25, 25 * DAY), [Ok(10_038), Ok(10_020), Ok(10_019)]);
        assert_eq!(
            emas(15, 15 * DAY),
            [
                Ok(10_038),
                Err("FEATURE_WARMUP{feature=ema20_d1,have=15,need=20}".to_owned()),
                Err("FEATURE_WARMUP{feature=ema21_d1,have=15,need=21}".to_owned())
            ]
        );
    }
}
