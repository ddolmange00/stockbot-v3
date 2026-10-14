//! The decision event's price and the latest D1 close.
//!
//! * `mark` — the event's price ([`crate::SubjectAnchors::decision_price`]) when its quality may be
//!   decided on (`Healthy` or `Degraded`, the lattice's own rule) and it fits the instrument's
//!   price scale; `mark_raw` — the same price whatever its quality (a breach at a price that may
//!   not be decided on arms the protective deadline); `mark_actionable` — whether `mark` has a
//!   value (no event price is false, never undecidable).
//! * `close_window_print` — the close-window event's price (the print the host picked for the
//!   closing judgement, carried as the decision price; the window itself is the judgment layer's
//!   `in_close_judgement_span`, de 10-14); `close_window_print_actionable` — it is of actionable
//!   quality, known by the instant and of the instant's market-local date (the host's
//!   `on_close_confirm` "today's, knowable now"), false otherwise.
//! * `d1_close` — the latest completed D1 bar's close.
//! * `trigger_close` — the close of the bar a bar-close event is of (the scan's own bar): the
//!   latest completed trigger-timeframe bar, when it ended at the event's bar end
//!   ([`crate::SubjectAnchors::event_bar_end_ns`]); a later bar latest, or none, cannot say.

use stock_data::calendar::session::{local_datetime, market_tz};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::quality::Quality;

use super::{Cell, Ctx, Value, input_state, lane_input, missing, undefined, warmup};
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

/// `close_window_print` (module doc).
pub(super) fn close_window_print(_: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    at_scale(subject, "close_window_print").map(|event| Value::Number(event.price))
}

/// `close_window_print_actionable` (module doc).
pub(super) fn close_window_print_actionable(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    let date = |at_ns: i64| local_datetime(at_ns, market_tz(subject.market)).date_naive();
    Ok(Value::Bool(
        at_scale(subject, "close_window_print_actionable").is_ok_and(|event| {
            actionable(event.quality)
                && event.observed_ns <= ctx.as_of
                && date(event.observed_ns) == date(ctx.as_of)
        }),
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

/// `trigger_close` (module doc).
pub(super) fn trigger_close(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "trigger_close";
    let (Some(timeframe), Some(event_end)) =
        (subject.anchors.trigger_tf, subject.anchors.event_bar_end_ns)
    else {
        return Err(undefined(F, "no_event_bar"));
    };
    let (bar, end) = ctx
        .bars(subject, timeframe, &lane_input(timeframe))?
        .last()
        .ok_or_else(|| warmup(F, 0, 1))?;
    if *end != event_end {
        return Err(undefined(F, "not_the_event_bar"));
    }
    bar.close()
        .normalize_to(subject.market.price_scale())
        .map(Value::Number)
        .map_err(|_| undefined(F, "price_scale"))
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

    /// The close-window print is the event's; actionable only when of actionable quality, known by
    /// the instant and of its Seoul date (06:30 UTC = 15:30 KST; 15:30 UTC the day before is
    /// already 00:30 KST that day).
    #[test]
    fn the_close_window_print_is_actionable_when_todays_and_known() {
        let utc = |day: u32, hour: u32, minute: u32| {
            chrono::NaiveDate::from_ymd_opt(2026, 10, day)
                .and_then(|d| d.and_hms_opt(hour, minute, 0))
                .and_then(|t| t.and_utc().timestamp_nanos_opt())
                .expect("instant")
        };
        let now = utc(14, 6, 30);
        let print = |quality: Quality, observed_ns: i64| {
            let mut subject = lot(0);
            subject.anchors.decision_price = Some(DecisionPrice {
                price: p(70_100),
                quality,
                observed_ns,
            });
            subject
        };
        let subjects = [
            print(Quality::Healthy, utc(14, 6, 25)),
            print(Quality::Healthy, utc(13, 15, 30)),
            print(Quality::Healthy, utc(13, 6, 30)),
            print(Quality::Healthy, utc(14, 6, 35)),
            print(Quality::Stale, utc(14, 6, 25)),
            lot(0),
        ];
        let names = ["close_window_print", "close_window_print_actionable"];
        let (columns, causes) = FeatureLayer::new(Sources::default())
            .subject_columns(&names, &subjects, AsOf::at(now))
            .expect("supply");
        let (Column::Number(prints), Column::Bool(actionable)) = (&columns[0].1, &columns[1].1)
        else {
            panic!("a number and a truth column");
        };
        assert_eq!(prints[0], Some(p(70_100)));
        assert_eq!(
            causes[&("close_window_print".to_owned(), 5)],
            "INPUT_MISSING{input=quote}"
        );
        assert_eq!(
            (0..subjects.len())
                .map(|i| Kleene::<u64>::lane(actionable, i))
                .collect::<Vec<_>>(),
            [
                Some(true),
                Some(true),
                Some(false),
                Some(false),
                Some(false),
                Some(false)
            ],
            "today's · today's in Seoul · yesterday's · after the instant · stale · none"
        );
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

    /// The trigger close is the event's bar's: the latest completed M15 bar when it ended at the
    /// event's bar end; a later bar latest, or no event bar, cannot say.
    #[test]
    fn trigger_close_is_the_event_bars_close() {
        const M15: i64 = 900_000_000_000;
        let lane = (0..3)
            .map(|k| {
                let ts = k * M15;
                (
                    bar(ts, 10_000, 10_100, 9_900, 10_000 + k * 10, 10),
                    ts + M15,
                )
            })
            .collect();
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M15, lane);
        let event = |end: Option<i64>| {
            let mut subject = lot(0);
            subject.anchors.trigger_tf = Some(Timeframe::M15);
            subject.anchors.event_bar_end_ns = end;
            subject
        };
        let subjects = [event(Some(3 * M15)), event(Some(2 * M15)), event(None)];
        let (columns, causes) = FeatureLayer::new(sources)
            .subject_columns(&["trigger_close"], &subjects, AsOf::at(3 * M15))
            .expect("supply");
        let Column::Number(values) = &columns[0].1 else {
            panic!("a number column");
        };
        let cell =
            |i: usize| values[i].ok_or_else(|| causes[&("trigger_close".to_owned(), i)].clone());
        assert_eq!(cell(0), Ok(p(10_020)));
        assert_eq!(
            cell(1),
            Err("FEATURE_UNDEFINED{feature=trigger_close,why=not_the_event_bar}".to_owned())
        );
        assert_eq!(
            cell(2),
            Err("FEATURE_UNDEFINED{feature=trigger_close,why=no_event_bar}".to_owned())
        );
    }
}
