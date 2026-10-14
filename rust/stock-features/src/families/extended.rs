//! The extended sessions' low (NXT, the KRX after-market, US pre / after), per `(lot, extended
//! session)` subject (`Subject::session`; D7: the sessions overlap and are judged apart).
//!
//! * `ext_low_session` — the lowest low of the session's minutes with volume, at the market's
//!   price scale: of the minutes that started at or after the session's start, have ended by the
//!   instant (`ts + 60 s ≤ now`) and were received by it, per minute the highest revision; the
//!   earliest minute wins a tie (the host's `extended_tape.rs` `read`, one implementation).
//! * `ext_low_ns` — the start of the minute that set it (the earliest of equal lows; the fact a
//!   sale decision names, and LIVE-12's `before_rebase`).
//! * `ext_low_present` — the session has such a minute (false otherwise, never undecidable).
//!
//! Which sessions are open and where each starts is the host's (wall-clock minutes, until the
//! calendars move here with the lanes); it hands each session's minutes, or why none.

use std::collections::BTreeMap;

use stock_domain::numeric::{Fixed, Price};

use super::{Cell, Ctx, Value, missing, not_produced, undefined, unreadable};
use crate::anchors::Subject;
use crate::sources::{ExtendedMinute, ExtendedTape};

/// One minute, ns.
const MINUTE_NS: i64 = 60_000_000_000;

/// The subject's extended session low and the start of the minute that set it (module doc), or
/// why none — `feature` names the column in an undefined cause.
fn session_low(ctx: &Ctx<'_>, subject: &Subject, feature: &str) -> Result<(Price, i64), String> {
    let session = subject
        .session
        .as_deref()
        .ok_or_else(|| undefined(feature, "not_an_extended_session_subject"))?;
    let (start_ns, minutes) = match ctx
        .sources
        .extended(subject.market, &subject.instrument, session)
        .ok_or_else(|| missing("bars_ext"))?
    {
        ExtendedTape::NotCollected => return Err(not_produced("bars_ext")),
        ExtendedTape::Unreadable => return Err(unreadable("bars_ext")),
        ExtendedTape::Minutes { start_ns, minutes } => (*start_ns, minutes),
    };
    let mut latest: BTreeMap<i64, &ExtendedMinute> = BTreeMap::new();
    for minute in minutes.iter().filter(|m| {
        m.ts_ns >= start_ns
            && m.ts_ns.saturating_add(MINUTE_NS) <= ctx.as_of
            && m.received_ns <= ctx.as_of
    }) {
        let held = latest.entry(minute.ts_ns).or_insert(minute);
        if minute.revision >= held.revision {
            *held = minute;
        }
    }
    let mut low: Option<(Price, i64)> = None;
    for minute in latest.values().filter(|m| m.volume > 0) {
        let below = match low {
            None => true,
            Some((held, _)) => {
                super::less(minute.low, held).ok_or_else(|| undefined(feature, "price_scale"))?
            }
        };
        if below {
            low = Some((minute.low, minute.ts_ns));
        }
    }
    low.ok_or_else(|| missing("bars_ext"))
}

/// `ext_low_session` (module doc).
pub(super) fn ext_low_session(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "ext_low_session";
    let (low, _) = session_low(ctx, subject, F)?;
    low.normalize_to(subject.market.price_scale())
        .map(Value::Number)
        .map_err(|_| undefined(F, "price_scale"))
}

/// `ext_low_ns` (module doc).
pub(super) fn ext_low_ns(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "ext_low_ns";
    let (_, at_ns) = session_low(ctx, subject, F)?;
    Fixed::new(at_ns, 0)
        .map(Value::Number)
        .map_err(|_| undefined(F, "out_of_range"))
}

/// `ext_low_present` (module doc).
pub(super) fn ext_low_present(ctx: &Ctx<'_>, i: usize, _: &Subject) -> Cell {
    Ok(Value::Bool(ctx.number("ext_low_session", i).is_ok()))
}

#[cfg(test)]
mod tests {
    use stock_domain::market::MarketId;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::{lot, p};
    use crate::anchors::Subject;
    use crate::sources::{ExtendedMinute, ExtendedTape};
    use crate::{AsOf, FeatureLayer, Sources};

    const M: i64 = 60_000_000_000;

    fn minute(ts: i64, low: i64, volume: i64, revision: u32) -> ExtendedMinute {
        ExtendedMinute {
            ts_ns: ts * M,
            low: p(low),
            volume,
            received_ns: (ts + 1) * M,
            revision,
        }
    }

    fn session(name: &str) -> Subject {
        let mut subject = lot(0);
        subject.session = Some(name.to_owned());
        subject
    }

    /// The low and its presence of each subject at minute `at`: `raw` / cause, truth.
    fn lows(sources: &Sources, subjects: &[Subject], at: i64) -> Vec<(Result<i64, String>, bool)> {
        let names = ["ext_low_session", "ext_low_present"];
        let (columns, causes) = FeatureLayer::new(sources.clone())
            .subject_columns(&names, subjects, AsOf::at(at * M))
            .expect("supply");
        let (Column::Number(values), Column::Bool(present)) = (&columns[0].1, &columns[1].1) else {
            panic!("a number and a truth column");
        };
        (0..subjects.len())
            .map(|i| {
                (
                    values[i]
                        .map(|v| v.raw())
                        .ok_or_else(|| causes[&(names[0].to_owned(), i)].clone()),
                    Kleene::<u64>::lane(present, i) == Some(true),
                )
            })
            .collect()
    }

    /// NXT after its start (minute 10): the minute before the start is not read; a minute without
    /// volume is not a low; a revision that takes the volume away drops its minute; the minute
    /// still running (14 at minute 14) is not read, ended (at 15) it is; the low's minute is the
    /// earliest of equal lows. The KRX after-market (its own subject) is not collected; a
    /// regular-session subject has no extended low.
    #[test]
    fn the_extended_low_reads_ended_traded_minutes_of_its_session() {
        let mut sources = Sources::default();
        sources.set_extended(
            MarketId::Kr,
            "000001",
            "NXT_AFTER",
            ExtendedTape::Minutes {
                start_ns: 10 * M,
                minutes: vec![
                    minute(9, 9_000, 50, 0),
                    minute(10, 9_950, 30, 0),
                    minute(11, 9_900, 0, 0),
                    minute(12, 9_920, 10, 0),
                    minute(12, 9_800, 0, 1),
                    minute(13, 9_950, 5, 0),
                    minute(14, 9_700, 5, 0),
                ],
            },
        );
        sources.set_extended(
            MarketId::Kr,
            "000001",
            "KRX_AFTER_MARKET",
            ExtendedTape::NotCollected,
        );
        let subjects = [session("NXT_AFTER"), session("KRX_AFTER_MARKET"), lot(0)];
        assert_eq!(
            lows(&sources, &subjects, 14),
            [
                (Ok(9_950), true),
                (Err("INPUT_NOT_PRODUCED{input=bars_ext}".to_owned()), false),
                (
                    Err(
                        "FEATURE_UNDEFINED{feature=ext_low_session,why=not_an_extended_session_subject}"
                            .to_owned()
                    ),
                    false
                ),
            ]
        );
        assert_eq!(lows(&sources, &subjects[..1], 15)[0], (Ok(9_700), true));
        // The minute that set it: 14 at minute 15; at 14 the two 9,950 lows (10 and 13) give the
        // earlier.
        let at_ns = |at: i64| {
            let (columns, _) = FeatureLayer::new(sources.clone())
                .subject_columns(&["ext_low_ns"], &subjects[..1], AsOf::at(at * M))
                .expect("supply");
            let Column::Number(values) = &columns[0].1 else {
                panic!("a number column");
            };
            values[0].map(|v| v.raw())
        };
        assert_eq!(at_ns(15), Some(14 * M));
        assert_eq!(at_ns(14), Some(10 * M));
        assert_eq!(
            lows(&sources, &subjects[..1], 10)[0],
            (Err("INPUT_MISSING{input=bars_ext}".to_owned()), false),
            "no minute of the session has ended"
        );
    }
}
