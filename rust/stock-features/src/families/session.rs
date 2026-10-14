//! The session's activity and the market-event age.
//!
//! * `vwap_turnover_session` — the session's turnover ÷ its volume from totals that miss no bar
//!   (`Healthy` only: a `Degraded` total is a VWAP of part of the session), at
//!   [`VWAP_EXTRA_DECIMALS`] past the price scale: a price compares with it as with the host's f64
//!   quotient (`manage.rs`), not with a VWAP rounded to the tick.
//! * `tick_rvol` — `SESSION.ACTIVITY`'s `tick_rvol` at a quality a decision may read (`Healthy` or
//!   `Degraded`).
//! * `market_event_age_ns` — the instant less the instrument's last material market event
//!   (`InstrumentGates::market_event_ns`, the §17 age axis); the request grade's threshold is the
//!   judgment layer's definition.

use stock_data::bar::to_f64;
use stock_domain::numeric::{Fixed, MAX_SCALE};
use stock_domain::quality::Quality;

use super::{Cell, Ctx, Value, input_state, missing, price_of, undefined};
use crate::anchors::Subject;
use crate::catalogue::VWAP_EXTRA_DECIMALS;

/// `vwap_turnover_session` (module doc).
pub(super) fn vwap_turnover_session(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "vwap_turnover_session";
    let activity = ctx
        .sources
        .session_activity(subject.market, &subject.instrument)
        .ok_or_else(|| missing("session_activity"))?;
    if let Some(cause) = input_state(
        "session_activity",
        activity.quality,
        subject.market,
        activity.observed_ns,
    ) {
        return Err(cause);
    }
    let (Some(turnover), Some(volume)) = (activity.turnover, activity.volume) else {
        return Err(missing("session_activity"));
    };
    if volume.raw() <= 0 {
        return Err(undefined(F, "no_volume"));
    }
    let scale = (subject.market.price_scale() + VWAP_EXTRA_DECIMALS).min(MAX_SCALE);
    price_of(to_f64(turnover) / to_f64(volume), scale)
        .map(Value::Number)
        .ok_or_else(|| undefined(F, "out_of_range"))
}

/// `tick_rvol` (module doc).
pub(super) fn tick_rvol(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    let activity = ctx
        .sources
        .session_activity(subject.market, &subject.instrument)
        .ok_or_else(|| missing("session_activity"))?;
    if activity.quality != Quality::Degraded
        && let Some(cause) = input_state(
            "session_activity",
            activity.quality,
            subject.market,
            activity.observed_ns,
        )
    {
        return Err(cause);
    }
    activity
        .tick_rvol
        .map(Value::Number)
        .ok_or_else(|| missing("session_activity"))
}

/// `market_event_age_ns` (module doc); an event after the instant keeps its instant
/// ([`crate::MarketEventExplanation`]).
pub(super) fn market_event_age_ns(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "market_event_age_ns";
    let at = ctx
        .sources
        .market_event_ns(subject.market, &subject.instrument)
        .ok_or_else(|| missing("market_event"))?;
    let Some(age) = ctx.as_of.checked_sub(at).filter(|age| *age >= 0) else {
        ctx.memo
            .market_event
            .borrow_mut()
            .insert(i, crate::MarketEventExplanation { at_ns: at });
        return Err(undefined(F, "event_after_as_of"));
    };
    Fixed::new(age, 0)
        .map(Value::Number)
        .map_err(|_| undefined(F, "out_of_range"))
}

#[cfg(test)]
mod tests {
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Fixed;
    use stock_domain::quality::Quality;
    use stock_strategy::eval::Column;

    use super::super::fixtures::lot;
    use crate::{AsOf, FeatureLayer, SessionActivity, Sources};

    fn fixed(raw: i64, scale: u8) -> Fixed {
        Fixed::new(raw, scale).expect("fixed")
    }

    fn numbers(layer: &FeatureLayer, names: &[&str], at: i64) -> Vec<Result<Fixed, String>> {
        let (columns, causes) = layer
            .subject_columns(names, &[lot(0)], AsOf::at(at))
            .expect("supply");
        columns
            .iter()
            .map(|(name, column)| match column {
                Column::Number(values) => {
                    values[0].ok_or_else(|| causes[&(name.clone(), 0)].clone())
                }
                _ => panic!("{name} is a number column"),
            })
            .collect()
    }

    /// The VWAP keeps six decimals past the won; a `Degraded` total gives no VWAP but the RVOL; the
    /// age is the instant less the event and an event after the instant is undefined.
    #[test]
    fn the_session_columns_read_their_fact_at_its_quality() {
        let names = ["vwap_turnover_session", "tick_rvol", "market_event_age_ns"];
        let mut sources = Sources::default();
        let activity = SessionActivity {
            quality: Quality::Healthy,
            turnover: Some(fixed(7_012_340, 0)),
            volume: Some(fixed(1_000, 0)),
            tick_rvol: Some(fixed(8_000, 4)),
            observed_ns: 900,
        };
        sources.set_session_activity(MarketId::Kr, "000001", activity);
        sources.set_market_event(MarketId::Kr, "000001", 400);
        assert_eq!(
            numbers(&FeatureLayer::new(sources.clone()), &names, 1_000),
            [
                Ok(fixed(7_012_340_000, 6)),
                Ok(fixed(8_000, 4)),
                Ok(fixed(600, 0))
            ]
        );
        sources.set_session_activity(
            MarketId::Kr,
            "000001",
            SessionActivity {
                quality: Quality::Degraded,
                ..activity
            },
        );
        assert_eq!(
            numbers(&FeatureLayer::new(sources), &names, 300),
            [
                Err("INPUT_PARTIAL{input=session_activity}".to_owned()),
                Ok(fixed(8_000, 4)),
                Err(
                    "FEATURE_UNDEFINED{feature=market_event_age_ns,why=event_after_as_of}"
                        .to_owned()
                )
            ]
        );
    }
}
