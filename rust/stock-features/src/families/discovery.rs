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
//! * `setup_pair_live` — the setups fact of the candidate's scope (`STRUCTURE.SETUPS` for a D1
//!   scope, the session's `STRUCTURE.SETUPS_M15` for an M15 one) is `HEALTHY`, judged and names
//!   the candidate's own pair (`read_setups_of`). A judged fact names a pair only with all its keys
//!   (`<fact_id>__entry`, `__invalidation`, `__detected_at_ns`, `__fired`, `__bucket_ready`,
//!   `__proximity_ok`): positive lines with the invalidation under the entry, a detection at scale
//!   0 in `(0, occurred]`, `bucket_ready` and `proximity_ok` set. One pair that breaks the shape
//!   makes the whole fact unreadable; an unjudged window decides nothing.
//! * `held_brk_setup_fired` — FLOW-1018 §1-8: a held lot's instrument's judged `STRUCTURE.SETUPS`
//!   names a breakout-family pair ([`breakout_family`]: A* · E5 · B1 · B2) that `fired`, its entry
//!   over the lot's average and its invalidation over the lot's stop — the re-breakout the
//!   pyramid guard may add on (pm `b5_held_brk`). Read as `setup_pair_live` reads the fact.
//! * `held_absorb_fired` — FLOW-1018 §1-5 rule 4: the same fact names `F4_ADVERSE_ABSORB_RECLAIM`
//!   fired — the absorption reclaim confirmed (the judge fires it only on a company that passes
//!   its quality gate): the absorption add's signal (pm `b7_absorb`).

use stock_data::screen::setups::{SETUP_TIMINGS, Timing, fact_id};
use stock_data::structure::breakout::Detector;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::Fixed;

use super::{Cell, Ctx, Value, input_state, less, missing, undefined, unreadable};
use crate::anchors::Subject;
use crate::sources::FactSnapshot;

/// The discovery fact of a detection.
pub const BREAKOUT: &str = "STRUCTURE.BREAKOUT";
/// The daily setups fact.
pub const SETUPS: &str = "STRUCTURE.SETUPS";
/// The session's intraday setups fact.
pub const SETUPS_M15: &str = "STRUCTURE.SETUPS_M15";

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

/// `setup_pair_live` (module doc).
pub(super) fn setup_pair_live(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "setup_pair_live";
    const INPUT: &str = "structure_setups";
    let setup = subject
        .setup
        .ok_or_else(|| undefined(F, "no_setup_context"))?;
    let pair = setup.pair.ok_or_else(|| undefined(F, "no_setup_pair"))?;
    let capability = match setup.scope {
        Timeframe::D1 => SETUPS,
        Timeframe::M15 => SETUPS_M15,
        _ => return Err(undefined(F, "scope")),
    };
    let fact = ctx
        .sources
        .fact(subject.market, &subject.instrument, capability)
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
        return Err(undefined(F, "fact_after_as_of"));
    }
    match fact.flags.get("setups_judged") {
        None => return Err(unreadable(INPUT)),
        Some(false) => return Err(undefined(F, "setups_unjudged")),
        Some(true) => {}
    }
    let named = named_pairs(fact).ok_or_else(|| unreadable(INPUT))?;
    Ok(Value::Bool(named.contains(&pair)))
}

/// The breakout family of a held lot's re-entry signal (FLOW-1018 §1-8): the A* breakouts,
/// E5's early-uptrend break of structure, the B1 / B2 retests.
pub(crate) fn breakout_family(setup: &str) -> bool {
    setup.starts_with('A') || ["E5_", "B1_", "B2_"].iter().any(|p| setup.starts_with(p))
}

/// The F4 setup (FLOW-1018 §1-5): the absorption reclaim.
pub(crate) const ABSORB_SETUP: &str = "F4_ADVERSE_ABSORB_RECLAIM";

/// `held_absorb_fired` (module doc).
pub(super) fn held_absorb_fired(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    let lines = held_lines(ctx, subject, "held_absorb_fired")?;
    Ok(Value::Bool(
        lines
            .iter()
            .any(|line| line.fired && line.setup == ABSORB_SETUP),
    ))
}

/// The pairs the held lot's instrument's judged daily setups fact names (module doc), read as
/// `setup_pair_live` reads it.
fn held_lines(ctx: &Ctx<'_>, subject: &Subject, feature: &str) -> Result<Vec<NamedLine>, String> {
    const INPUT: &str = "structure_setups";
    let fact = ctx
        .sources
        .fact(subject.market, &subject.instrument, SETUPS)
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
        return Err(undefined(feature, "fact_after_as_of"));
    }
    match fact.flags.get("setups_judged") {
        None => return Err(unreadable(INPUT)),
        Some(false) => return Err(undefined(feature, "setups_unjudged")),
        Some(true) => {}
    }
    named_lines(fact).ok_or_else(|| unreadable(INPUT))
}

/// `held_brk_setup_fired` (module doc).
pub(super) fn held_brk_setup_fired(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "held_brk_setup_fired";
    let (Some(average), Some(stop)) = (subject.anchors.avg_price, subject.anchors.stop) else {
        return Err(undefined(F, "no_held_lot"));
    };
    let lines = held_lines(ctx, subject, F)?;
    Ok(Value::Bool(lines.iter().any(|line| {
        line.fired
            && breakout_family(line.setup)
            && less(average, line.entry) == Some(true)
            && less(stop, line.invalidation) == Some(true)
    })))
}

/// One pair a judged setups fact names, with its lines and whether it fired.
struct NamedLine {
    setup: &'static str,
    timing: Timing,
    entry: Fixed,
    invalidation: Fixed,
    fired: bool,
}

/// The pairs a judged setups fact names (module doc); `None` when one breaks the shape.
fn named_pairs(fact: &FactSnapshot) -> Option<Vec<(&'static str, Timing)>> {
    Some(
        named_lines(fact)?
            .into_iter()
            .map(|line| (line.setup, line.timing))
            .collect(),
    )
}

/// The pairs a judged setups fact names with their lines (module doc); `None` when one breaks
/// the shape.
fn named_lines(fact: &FactSnapshot) -> Option<Vec<NamedLine>> {
    let mut named = Vec::new();
    for (setup, timing) in SETUP_TIMINGS {
        let id = fact_id(setup, timing);
        let key = |field: &str| format!("{id}__{field}");
        let values = ["entry", "invalidation", "detected_at_ns"]
            .map(|field| fact.values.get(&key(field)).copied());
        let flags = ["fired", "bucket_ready", "proximity_ok"]
            .map(|field| fact.flags.get(&key(field)).copied());
        if values.iter().all(Option::is_none) && flags.iter().all(Option::is_none) {
            continue;
        }
        let (
            [Some(entry), Some(invalidation), Some(detected)],
            [Some(fired), Some(true), Some(true)],
        ) = (values, flags)
        else {
            return None;
        };
        if entry.raw() <= 0 || invalidation.raw() <= 0 || less(invalidation, entry) != Some(true) {
            return None;
        }
        if detected.scale() != 0 || detected.raw() <= 0 || detected.raw() > fact.occurred_ns {
            return None;
        }
        named.push(NamedLine {
            setup,
            timing,
            entry,
            invalidation,
            fired,
        });
    }
    Some(named)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_data::screen::setups::Timing;
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Fixed;
    use stock_domain::quality::Quality;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::lot;
    use super::{BREAKOUT, SETUPS};
    use crate::anchors::{SetupContext, Subject};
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

    /// A healthy setups fact, `judged` (none = no flag), naming `pairs` (fact id, E, X).
    fn setups(judged: Option<bool>, pairs: &[(&str, i64, i64)]) -> FactSnapshot {
        let mut values = BTreeMap::new();
        let mut flags = BTreeMap::new();
        if let Some(judged) = judged {
            flags.insert("setups_judged".to_owned(), judged);
        }
        for (id, entry, invalidation) in pairs {
            values.insert(format!("{id}__entry"), fixed(*entry));
            values.insert(format!("{id}__invalidation"), fixed(*invalidation));
            values.insert(format!("{id}__detected_at_ns"), fixed(900));
            for flag in ["fired", "bucket_ready", "proximity_ok"] {
                flags.insert(format!("{id}__{flag}"), true);
            }
        }
        FactSnapshot {
            capability_quality: Quality::Healthy,
            occurred_ns: 1_000,
            available_ns: 1_000,
            values,
            codes: BTreeMap::new(),
            flags,
        }
    }

    /// A candidate of instrument `instrument` and `pair`, judged on `scope`.
    fn candidate(instrument: &str, pair: (&'static str, Timing), scope: Timeframe) -> Subject {
        let mut subject = lot(0);
        subject.instrument = instrument.to_owned();
        subject.setup = Some(SetupContext {
            pair: Some(pair),
            scope,
            support: None,
            has_support: false,
            setup_v2: true,
            anchor_observed_ns: None,
            intraday_momentum: false,
            price_tf: Timeframe::M1,
            score_tables: stock_strategy::playbook::score::ScoreTables::V1,
        });
        subject
    }

    /// FLOW-1018 §1-8: a held lot's breakout signal — a fired breakout-family pair with its E over
    /// the average and its X over the stop; a support pair, a pair not fired, an X at or under the
    /// stop or an E at or under the average is none; an unjudged window decides nothing.
    #[test]
    fn a_held_lots_breakout_signal_is_a_fired_breakout_pair_over_its_lines() {
        let mut sources = Sources::default();
        let mut fact = setups(
            Some(true),
            &[
                ("a2_box_breakout_t2", 10_500, 9_600),
                ("c4_support_zone_t4", 9_800, 9_700),
                ("a6_donchian_20_t2", 10_600, 9_800),
            ],
        );
        fact.flags
            .insert("a6_donchian_20_t2__fired".to_owned(), false);
        sources.set_fact(MarketId::Kr, "000001", SETUPS, fact);
        sources.set_fact(MarketId::Kr, "000002", SETUPS, setups(Some(false), &[]));
        let held = |instrument: &str, average: i64, stop: i64| {
            let mut subject = lot(0);
            subject.instrument = instrument.to_owned();
            subject.anchors.avg_price = Some(fixed(average));
            subject.anchors.stop = Some(fixed(stop));
            subject
        };
        let subjects = [
            held("000001", 10_000, 9_000),
            held("000001", 10_000, 9_600),
            held("000001", 10_500, 9_000),
            held("000002", 10_000, 9_000),
        ];
        let (columns, causes) = FeatureLayer::new(sources)
            .subject_columns(&["held_brk_setup_fired"], &subjects, AsOf::at(2_000))
            .expect("supply");
        let Column::Bool(words) = &columns[0].1 else {
            panic!("a truth column");
        };
        let cells: Vec<Result<bool, String>> = (0..subjects.len())
            .map(|i| {
                Kleene::<u64>::lane(words, i)
                    .ok_or_else(|| causes[&("held_brk_setup_fired".to_owned(), i)].clone())
            })
            .collect();
        assert_eq!(
            cells,
            [
                Ok(true),
                Ok(false),
                Ok(false),
                Err(
                    "FEATURE_UNDEFINED{feature=held_brk_setup_fired,why=setups_unjudged}"
                        .to_owned()
                ),
            ]
        );
    }

    /// FLOW-1018 §1-5 rule 4: a held lot's absorption signal — the F4 pair fired on its
    /// instrument's judged fact; named and not fired is none.
    #[test]
    fn a_held_lots_absorption_signal_is_the_fired_f4_pair() {
        const F4: &str = "f4_adverse_absorb_reclaim_t3";
        let mut sources = Sources::default();
        sources.set_fact(
            MarketId::Kr,
            "000001",
            SETUPS,
            setups(Some(true), &[(F4, 10_500, 9_600)]),
        );
        let mut quiet = setups(Some(true), &[(F4, 10_500, 9_600)]);
        quiet.flags.insert(format!("{F4}__fired"), false);
        sources.set_fact(MarketId::Kr, "000002", SETUPS, quiet);
        let held = |instrument: &str| {
            let mut subject = lot(0);
            subject.instrument = instrument.to_owned();
            subject
        };
        let subjects = [held("000001"), held("000002")];
        let (columns, causes) = FeatureLayer::new(sources)
            .subject_columns(&["held_absorb_fired"], &subjects, AsOf::at(2_000))
            .expect("supply");
        let Column::Bool(words) = &columns[0].1 else {
            panic!("a truth column");
        };
        let cells: Vec<Result<bool, String>> = (0..subjects.len())
            .map(|i| {
                Kleene::<u64>::lane(words, i)
                    .ok_or_else(|| causes[&("held_absorb_fired".to_owned(), i)].clone())
            })
            .collect();
        assert_eq!(cells, [Ok(true), Ok(false)]);
    }

    /// The candidate's own pair named by its scope's judged fact is live; another pair is not; the
    /// session's fact absent is missing; one pair out of shape makes the fact unreadable; an
    /// unjudged window decides nothing.
    #[test]
    fn setup_pair_live_reads_the_scopes_setups_fact() {
        let mut sources = Sources::default();
        let mut set = |instrument: &str, fact: FactSnapshot| {
            sources.set_fact(MarketId::Kr, instrument, SETUPS, fact);
        };
        set(
            "000001",
            setups(Some(true), &[("a2_box_breakout_t2", 10_000, 9_500)]),
        );
        set(
            "000002",
            setups(Some(true), &[("a2_box_breakout_t2", 10_000, 10_500)]),
        );
        set("000003", setups(Some(false), &[]));
        let brk = ("A2_BOX_BREAKOUT", Timing::LineCross);
        let pull = ("C4_SUPPORT_ZONE", Timing::LimitAtLine);
        let subjects = [
            candidate("000001", brk, Timeframe::D1),
            candidate("000001", pull, Timeframe::D1),
            candidate("000001", brk, Timeframe::M15),
            candidate("000002", brk, Timeframe::D1),
            candidate("000003", brk, Timeframe::D1),
        ];
        let (columns, causes) = FeatureLayer::new(sources)
            .subject_columns(&["setup_pair_live"], &subjects, AsOf::at(2_000))
            .expect("supply");
        let Column::Bool(words) = &columns[0].1 else {
            panic!("a truth column");
        };
        let cells: Vec<Result<bool, String>> = (0..subjects.len())
            .map(|i| {
                Kleene::<u64>::lane(words, i)
                    .ok_or_else(|| causes[&("setup_pair_live".to_owned(), i)].clone())
            })
            .collect();
        assert_eq!(
            cells,
            [
                Ok(true),
                Ok(false),
                Err("INPUT_MISSING{input=structure_setups}".to_owned()),
                Err("INPUT_UNREADABLE{input=structure_setups}".to_owned()),
                Err("FEATURE_UNDEFINED{feature=setup_pair_live,why=setups_unjudged}".to_owned()),
            ]
        );
    }
}
