//! Volatility: `atr_14`, the D1 ATR14 (Wilder) of the completed D1 bars a decision may read, at the
//! instrument's price scale — the host's `manage.rs` `daily_atr` (`wilder_atr(daily, 14)`, rounded
//! by its `to_price`), one implementation (`stock_data::indicators::wilder_atr`).

use stock_data::bar::Bar;
use stock_data::indicators::wilder_atr;
use stock_domain::arrow_schema::Timeframe;

use super::{Cell, Ctx, Value, price_of, undefined, unreadable, warmup};
use crate::anchors::Subject;

/// The ATR's period.
pub const ATR_PERIOD: usize = 14;

/// `atr_14` (module doc).
pub(super) fn atr_14(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "atr_14";
    let d1: Vec<Bar> = ctx
        .bars(subject, Timeframe::D1, "bars_d1")?
        .iter()
        .map(|(bar, _)| *bar)
        .collect();
    let Some(last) = d1.last() else {
        return Err(warmup(F, 0, ATR_PERIOD + 1));
    };
    match wilder_atr(&d1, ATR_PERIOD) {
        Err(_) => Err(unreadable("bars_d1")),
        Ok(None) if d1.len() <= ATR_PERIOD => Err(warmup(F, d1.len(), ATR_PERIOD + 1)),
        Ok(None) => Err(undefined(F, "not_positive")),
        Ok(Some(atr)) => price_of(atr.stat(), last.price_scale())
            .map(Value::Number)
            .ok_or_else(|| undefined(F, "out_of_range")),
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{DAY, bar, flat_days, lot, p};
    use crate::{AsOf, FeatureLayer, Sources};
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_strategy::eval::Column;

    /// The column is the kernel's ATR at the price scale; fourteen bars are a warmup that says how
    /// many it has; a bar ending after the instant is not read; no lane is the lane's absence.
    #[test]
    fn atr_14_is_the_wilder_atr_as_of_the_instant() {
        let mut d1 = flat_days(20, 10_000);
        d1.push((bar(20 * DAY, 10_000, 10_000, 9_600, 9_650, 10), 21 * DAY));
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1.clone());
        let layer = FeatureLayer::new(sources);
        let atr = |at: i64| {
            let (columns, causes) = layer
                .subject_columns(&["atr_14"], &[lot(0)], AsOf::at(at))
                .expect("supply");
            let Column::Number(values) = &columns[0].1 else {
                panic!("a number column");
            };
            (values[0], causes.into_values().next())
        };
        // 20 TRs of 20, then 400: (20 × 13 + 400) / 14 = 47.14 → 47.
        assert_eq!(atr(21 * DAY), (Some(p(47)), None));
        assert_eq!(
            atr(20 * DAY),
            (Some(p(20)), None),
            "the last bar ends after it"
        );
        assert_eq!(
            atr(14 * DAY),
            (
                None,
                Some("FEATURE_WARMUP{feature=atr_14,have=14,need=15}".to_owned())
            )
        );
        let none = FeatureLayer::new(Sources::default());
        let (_, causes) = none
            .subject_columns(&["atr_14"], &[lot(0)], AsOf::at(21 * DAY))
            .expect("supply");
        assert_eq!(
            causes.into_values().collect::<Vec<_>>(),
            ["INPUT_MISSING{input=bars_d1}"]
        );
    }
}
