//! The decision event's price and the latest D1 close.
//!
//! * `mark` — the event's price ([`crate::SubjectAnchors::decision_price`]) when its quality may be
//!   decided on (`Healthy` or `Degraded`, the lattice's own rule) and it fits the instrument's
//!   price scale; `mark_raw` — the same price whatever its quality (a breach at a price that may
//!   not be decided on arms the protective deadline); `mark_actionable` — whether `mark` has a
//!   value (no event price is false, never undecidable).
//! * `d1_close` — the latest completed D1 bar's close.

use stock_domain::arrow_schema::Timeframe;
use stock_domain::quality::Quality;

use super::{Cell, Ctx, Value, input_state, missing, undefined, warmup};
use crate::anchors::{DecisionPrice, Subject};

/// The event price at the instrument's price scale, or why none (`feature` names the column).
fn at_scale(subject: &Subject, feature: &str) -> Result<DecisionPrice, String> {
    let event = subject
        .anchors
        .decision_price
        .ok_or_else(|| missing("quote"))?;
    let price = event
        .price
        .normalize_to(subject.market.price_scale())
        .map_err(|_| undefined(feature, "price_scale"))?;
    Ok(DecisionPrice { price, ..event })
}

/// Whether a price of `quality` may be decided on.
const fn actionable(quality: Quality) -> bool {
    matches!(quality, Quality::Healthy | Quality::Degraded)
}

/// `mark` (module doc).
pub(super) fn mark(_: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    let event = at_scale(subject, "mark")?;
    if !actionable(event.quality)
        && let Some(cause) = input_state("quote", event.quality, subject.market, event.observed_ns)
    {
        return Err(cause);
    }
    Ok(Value::Number(event.price))
}

/// `mark_raw` (module doc).
pub(super) fn mark_raw(_: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    at_scale(subject, "mark_raw").map(|event| Value::Number(event.price))
}

/// `mark_actionable` (module doc).
pub(super) fn mark_actionable(_: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    Ok(Value::Bool(
        at_scale(subject, "mark_actionable").is_ok_and(|event| actionable(event.quality)),
    ))
}

/// `d1_close` (module doc).
pub(super) fn d1_close(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    let (bar, _) = ctx
        .bars(subject, Timeframe::D1, "bars_d1")?
        .last()
        .ok_or_else(|| warmup("d1_close", 0, 1))?;
    bar.close()
        .normalize_to(subject.market.price_scale())
        .map(Value::Number)
        .map_err(|_| undefined("d1_close", "price_scale"))
}

#[cfg(test)]
mod tests {
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Price;
    use stock_domain::quality::Quality;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::{DAY, bar, flat_days, lot, p};
    use crate::anchors::{DecisionPrice, Subject};
    use crate::{AsOf, FeatureLayer, Sources};

    /// `mark`, `mark_raw`, `mark_actionable` of one subject: `raw@scale` / truth, or the cause.
    fn marks(subject: Subject) -> [Result<String, String>; 3] {
        let names = ["mark", "mark_raw", "mark_actionable"];
        let (columns, causes) = FeatureLayer::new(Sources::default())
            .subject_columns(&names, &[subject], AsOf::at(1))
            .expect("supply");
        let cell = |i: usize| {
            let value = match &columns[i].1 {
                Column::Number(values) => values[0].map(|v| format!("{}@{}", v.raw(), v.scale())),
                Column::Bool(words) => Kleene::<u64>::lane(words, 0).map(|t| t.to_string()),
                Column::Code(_) => None,
            };
            value.ok_or_else(|| causes[&(names[i].to_owned(), 0)].clone())
        };
        [cell(0), cell(1), cell(2)]
    }

    fn priced(price: Price, quality: Quality) -> Subject {
        let mut subject = lot(0);
        subject.anchors.decision_price = Some(DecisionPrice {
            price,
            quality,
            observed_ns: 500,
        });
        subject
    }

    fn ok(text: &str) -> Result<String, String> {
        Ok(text.to_owned())
    }

    /// The three marks of one event price at each quality; a US price at scale 2 is read at the
    /// market's scale 4; no event price is no mark and not actionable.
    #[test]
    fn the_marks_read_the_event_price_at_its_quality() {
        assert_eq!(
            marks(priced(p(70_100), Quality::Degraded)),
            [ok("70100@0"), ok("70100@0"), ok("true")]
        );
        assert_eq!(
            marks(priced(p(70_100), Quality::Stale)),
            [
                Err("INPUT_STALE{input=quote,as_of=500}".to_owned()),
                ok("70100@0"),
                ok("false")
            ]
        );
        let mut us = priced(Price::new(12_345, 2).expect("price"), Quality::Healthy);
        us.market = MarketId::Us;
        assert_eq!(marks(us), [ok("1234500@4"), ok("1234500@4"), ok("true")]);
        let missing = Err("INPUT_MISSING{input=quote}".to_owned());
        assert_eq!(marks(lot(0)), [missing.clone(), missing, ok("false")]);
    }

    /// The latest completed D1 close as of the instant.
    #[test]
    fn d1_close_is_the_latest_completed_close() {
        let mut d1 = flat_days(3, 10_000);
        d1[2].0 = bar(2 * DAY, 10_000, 10_100, 9_900, 10_050, 10);
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
        let close = |at: i64| {
            let (columns, _) = FeatureLayer::new(sources.clone())
                .subject_columns(&["d1_close"], &[lot(0)], AsOf::at(at))
                .expect("supply");
            match &columns[0].1 {
                Column::Number(values) => values[0],
                _ => panic!("a number column"),
            }
        };
        assert_eq!(close(3 * DAY), Some(p(10_050)));
        assert_eq!(
            close(2 * DAY),
            Some(p(10_000)),
            "the third bar ends after it"
        );
    }
}
