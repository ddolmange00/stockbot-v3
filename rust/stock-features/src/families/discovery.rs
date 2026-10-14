//! The discovery facts a candidate's entry reads (`discovery.rs`, one reading each):
//!
//! * `detection_live` — the instrument's `STRUCTURE.BREAKOUT` fact is a live detection: its
//!   capability `HEALTHY` (the view's state, not the fact's own quality), `breakout_detected`
//!   set, a positive `breakout_level`, a positive `base_low` if stated, a known
//!   `breakout_detector` (`stock_data::structure::breakout::Detector`), and a `detected_at_ns` at
//!   scale 0 in `(0, occurred]` (`read_breakout`). A detection that ended is false; a fact that
//!   breaks the shape is unreadable. Whether the package's rule takes the detector is the
//!   definition's.
//! * `breakout_detector` — the live detection's detector code (`MOMENTUM_52W`, `RECTANGLE`); no
//!   live detection has none.

use stock_data::structure::breakout::Detector;

use super::{Cell, Ctx, Value, input_state, missing, undefined, unreadable};
use crate::anchors::Subject;

/// The discovery fact of a detection.
pub const BREAKOUT: &str = "STRUCTURE.BREAKOUT";

/// `detection_live` (module doc).
pub(super) fn detection_live(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const INPUT: &str = "discovery";
    let fact = ctx
        .sources
        .fact(subject.market, &subject.instrument, BREAKOUT)
        .ok_or_else(|| missing(INPUT))?;
    if let Some(cause) = input_state(
        INPUT,
        fact.capability_quality,
        subject.market,
        fact.occurred_ns,
    ) {
        return Err(cause);
    }
    if fact.available_ns > ctx.as_of {
        return Err(undefined("detection_live", "fact_after_as_of"));
    }
    match fact.flags.get("breakout_detected") {
        None => return Err(unreadable(INPUT)),
        Some(false) => return Ok(Value::Bool(false)),
        Some(true) => {}
    }
    let level_ok = fact
        .values
        .get("breakout_level")
        .is_some_and(|level| level.raw() > 0);
    let base_ok = fact.values.get("base_low").is_none_or(|low| low.raw() > 0);
    let detector_ok = fact.codes.get("breakout_detector").is_some_and(|code| {
        Detector::ALL
            .into_iter()
            .any(|detector| detector.code() == code.as_str())
    });
    let detected_ok = fact
        .values
        .get("detected_at_ns")
        .is_some_and(|at| at.scale() == 0 && at.raw() > 0 && at.raw() <= fact.occurred_ns);
    if level_ok && base_ok && detector_ok && detected_ok {
        Ok(Value::Bool(true))
    } else {
        Err(unreadable(INPUT))
    }
}

/// `breakout_detector` (module doc).
pub(super) fn breakout_detector(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    if !ctx.truth("detection_live", i)? {
        return Err(undefined("breakout_detector", "no_live_detection"));
    }
    ctx.sources
        .fact(subject.market, &subject.instrument, BREAKOUT)
        .and_then(|fact| fact.codes.get("breakout_detector"))
        .map(|code| Value::Code(code.clone()))
        .ok_or_else(|| unreadable("discovery"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_domain::market::MarketId;
    use stock_domain::numeric::Fixed;
    use stock_domain::quality::Quality;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::lot;
    use super::BREAKOUT;
    use crate::{AsOf, FactSnapshot, FeatureLayer, Sources};

    fn fixed(raw: i64) -> Fixed {
        Fixed::new(raw, 0).expect("fixed")
    }

    fn breakout(quality: Quality, detected: bool, detector: &str) -> FactSnapshot {
        FactSnapshot {
            capability_quality: quality,
            occurred_ns: 1_000,
            available_ns: 1_000,
            values: BTreeMap::from([
                ("breakout_level".to_owned(), fixed(10_000)),
                ("detected_at_ns".to_owned(), fixed(900)),
            ]),
            codes: BTreeMap::from([("breakout_detector".to_owned(), detector.to_owned())]),
            flags: BTreeMap::from([("breakout_detected".to_owned(), detected)]),
        }
    }

    fn live(fact: Option<FactSnapshot>) -> Result<bool, String> {
        let mut sources = Sources::default();
        if let Some(fact) = fact {
            sources.set_fact(MarketId::Kr, "000001", BREAKOUT, fact);
        }
        let (columns, causes) = FeatureLayer::new(sources)
            .subject_columns(&["detection_live"], &[lot(0)], AsOf::at(2_000))
            .expect("supply");
        let Column::Bool(words) = &columns[0].1 else {
            panic!("a truth column");
        };
        Kleene::<u64>::lane(words, 0)
            .ok_or_else(|| causes[&("detection_live".to_owned(), 0)].clone())
    }

    /// A healthy detection is live; an ended one is not; an unknown detector breaks the shape; a
    /// degraded capability or no fact says why.
    #[test]
    fn detection_live_reads_the_breakout_fact_as_discovery_does() {
        assert_eq!(
            live(Some(breakout(Quality::Healthy, true, "RECTANGLE"))),
            Ok(true)
        );
        assert_eq!(
            live(Some(breakout(Quality::Healthy, false, "RECTANGLE"))),
            Ok(false)
        );
        assert_eq!(
            live(Some(breakout(Quality::Healthy, true, "TRIANGLE"))),
            Err("INPUT_UNREADABLE{input=discovery}".to_owned())
        );
        assert_eq!(
            live(Some(breakout(Quality::Degraded, true, "RECTANGLE"))),
            Err("INPUT_PARTIAL{input=discovery}".to_owned())
        );
        assert_eq!(live(None), Err("INPUT_MISSING{input=discovery}".to_owned()));
    }

    /// A live detection's detector is its code; an ended one has none.
    #[test]
    fn breakout_detector_is_the_live_detections() {
        let detector = |fact: FactSnapshot| {
            let mut sources = Sources::default();
            sources.set_fact(MarketId::Kr, "000001", BREAKOUT, fact);
            let (columns, causes) = FeatureLayer::new(sources)
                .subject_columns(&["breakout_detector"], &[lot(0)], AsOf::at(2_000))
                .expect("supply");
            let Column::Code(codes) = &columns[0].1 else {
                panic!("a code column");
            };
            codes[0]
                .clone()
                .ok_or_else(|| causes[&("breakout_detector".to_owned(), 0)].clone())
        };
        assert_eq!(
            detector(breakout(Quality::Healthy, true, "MOMENTUM_52W")),
            Ok("MOMENTUM_52W".to_owned())
        );
        assert_eq!(
            detector(breakout(Quality::Healthy, false, "RECTANGLE")),
            Err("FEATURE_UNDEFINED{feature=breakout_detector,why=no_live_detection}".to_owned())
        );
    }
}
