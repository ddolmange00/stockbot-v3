//! The data and market states, each a code of its closed set (`crate::catalogue`; de S4f — a state
//! is one column, its boolean predicates the judgment layer's definitions, and a mode's exemption
//! — Replay passing an absent quote or an unobserved designation — the definition's too).
//!
//! * `truth_state` — the broker reconciliation row of the supply's account × the instrument (the
//!   host's `plan.rs` `truth_condition` and the fresh set of `CapitalView`): `MATCHED` when
//!   [`truth_admits_new_risk`] (stamped at most a minute after now, at most five minutes old), a
//!   `MATCHED` row outside it `LAPSED`,
//!   `DIVERGED_UNKNOWN` → `DIVERGED`, `RECOVERING`, any other state `UNREADABLE`, no row `MISSING`;
//!   a view read without rows is no state. Since FIX-1025 D2 the host stamps the rows from the
//!   account's broker reads (`HostService::capital_view`: every instrument of the account
//!   `MATCHED` at the reads' instant while they are fresh), so this column states the account's
//!   one rule per instrument; a pair's own reconcile row no longer refuses new risk.
//! * `quote_state` — the runner's quote (`plan.rs` `quote_state`, decided future → age →
//!   quality): `ABSENT`, `AHEAD` (as of after now), `STALE` (older than the runner's
//!   `quote_max_age_ns`, strictly), `UNHEALTHY` (not `Healthy`), `USABLE`. The manage pass's
//!   `Unusable` is `AHEAD`, `STALE` or `UNHEALTHY`.
//! * `vi_state` — the KRX volatility interruption (`vi.rs` `vi_state_at` and `vi_hold`): of the
//!   answers knowable now, per answer instant the highest revision; none → `NO_OBSERVATION`, the
//!   newest older than [`VI_MAX_AGE_NS`] → `STALE`, an unreadable answer → `UNREADABLE`, `ACTIVE`,
//!   or a run of `CLEAR` answers (no gap the run cannot bridge, [`vi_run_continues`]: 30 s, 90 s
//!   between two answers inside 09:01–15:15 Seoul) that started less than [`VI_RESUME_NS`] ago →
//!   `RESUMING`, else `CLEAR`. The day's first clear answer and the first after a gap also start
//!   a run (the host's reading, kept). No VI source → `NO_SOURCE`, an
//!   unreadable lake → `LAKE_UNREADABLE`; a market without VI (US) → `CLEAR`.
//! * `designation_state` — the KRX designation (`stock_data::kr_status::classify_features` over
//!   the `kr_status` fields): `BLOCKED`, `CLEAR`, `UNKNOWN` (a field missing or a code outside the
//!   table); no features lake or master id → `NO_SOURCE`, no answer since the session began →
//!   `NO_OBSERVATION`; US → `CLEAR`. The fields' admission (15 minutes after their availability,
//!   the session's date) is the reader's — the host's until the features-lake read moves here.

use std::collections::BTreeMap;

use stock_data::kr_status::{Designation, classify_features};
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;

use super::{Cell, Ctx, Value, missing, not_produced, undefined};
use crate::anchors::Subject;
use crate::sources::{DesignationSource, ViObservation, ViObserved, ViSource};
use crate::supply::{DesignationExplanation, QuoteExplanation, TruthExplanation, ViExplanation};

/// A VI answer older than this is stale. The readers' one definition — this layer's `vi_state`
/// and the host's `composition/vi.rs` `vi_state_at` read it here; the collector sizes its poll
/// against it (`stock_stream::vi::VI_MAX_AGE_NS`, held equal by an assertion in the host, which
/// depends on both crates: this one cannot depend on the collector's).
pub const VI_MAX_AGE_NS: i64 = 30_000_000_000;
/// After a VI clears, new risk waits this long (`STRATEGY.md` §5-1 X-3, the host's
/// `VI_RESUME_HOLD_NS`) — the `RESUMING` span, the column key's parameter.
pub const VI_RESUME_NS: i64 = 60_000_000_000;
/// Two neighbouring `CLEAR` answers further apart than this break a clear run
/// ([`vi_run_continues`]) — what happened between them is unknown — unless both lie in
/// [`VI_MEASURED_WINDOW_KST_S`].
pub const VI_RUN_GAP_NS: i64 = 30_000_000_000;
/// The run gap between two `CLEAR` answers that both lie in [`VI_MEASURED_WINDOW_KST_S`]: below
/// the shortest VI measured there, so no whole VI fits between them unseen. Measured on the
/// `kis_vi` job's rows (lake `events` `source=kis_vi`, 2026-09-14..10-30, 31 sessions): of 3,291
/// VIs triggered 09:01:00–15:15:00 none lasted under 121 s (`vi_cncl_hour − cntg_vi_hour`); those
/// triggered 09:00–09:01 lasted 113 s at least; after 15:15 the 15:20 closing call cuts them (56
/// of 104 under 121 s, the shortest 5 s) — outside the window the gap stays [`VI_RUN_GAP_NS`].
/// Why it matters: the poll's answers came 40 s apart (2026-10-30), and every gap over 30 s
/// restarted the run and its 60 s hold.
pub const VI_RUN_GAP_MEASURED_NS: i64 = 90_000_000_000;
/// The window [`VI_RUN_GAP_MEASURED_NS`] was measured in: Seoul seconds of the day, both ends
/// included — 09:01:00 to 15:15:00.
pub const VI_MEASURED_WINDOW_KST_S: (u32, u32) = (9 * 3600 + 60, 15 * 3600 + 15 * 60);

/// Whether two neighbouring `CLEAR` answers received at `before_ns` and `after_ns` keep one clear
/// run: at most [`VI_RUN_GAP_NS`] apart, or at most [`VI_RUN_GAP_MEASURED_NS`] apart with both in
/// [`VI_MEASURED_WINDOW_KST_S`]. The rule of both readers (`vi_state` here, the host's
/// `vi_state_at`).
pub fn vi_run_continues(before_ns: i64, after_ns: i64) -> bool {
    let gap = after_ns.saturating_sub(before_ns);
    if gap <= VI_RUN_GAP_NS {
        return true;
    }
    gap <= VI_RUN_GAP_MEASURED_NS && in_measured_window(before_ns) && in_measured_window(after_ns)
}

/// Whether `at_ns` falls in [`VI_MEASURED_WINDOW_KST_S`].
fn in_measured_window(at_ns: i64) -> bool {
    use chrono::Timelike;
    let local =
        stock_data::calendar::local_datetime(at_ns, stock_data::calendar::market_tz(MarketId::Kr));
    let (from, to) = VI_MEASURED_WINDOW_KST_S;
    (from..=to).contains(&local.num_seconds_from_midnight())
}

/// A `MATCHED` broker answer stamped up to this long after the decision instant still admits
/// new risk: the truth table keeps each pair's latest answer only, so a renewal landing during a
/// tick replaces the one the tick began under (2026-10-21: every afternoon `TRUTH_LAPSED` was
/// MATCHED and stamped 0–1.9 s after its decision). The bound keeps a clock gone forward out.
pub const TRUTH_AHEAD_NS: i64 = 60_000_000_000;

/// How old a `MATCHED` broker answer may be and still admit new risk. Truth guards against a
/// fill or manual trade the ledger never saw; a divergence turns the row `DIVERGED_UNKNOWN` /
/// `RECOVERING` at once (blocks at any age) and the ledger's own working orders (UNKNOWN
/// included) block the instrument, so the age only has to catch a reconcile loop that stopped
/// answering — five minutes, not the 15 s answer validity judged to the second (owner
/// 2026-10-21: no precise-time comparisons on the entry path).
pub const TRUTH_MAX_AGE_NS: i64 = 300_000_000_000;

/// Whether a broker answer is `MATCHED` and recent at `now_ns` — the planner's truth column over
/// the host's stamps (module doc) and execd's drive, which asks a pair's answer first when not.
pub fn truth_admits_new_risk(state: &str, observed_at_ns: i64, now_ns: i64) -> bool {
    state == "MATCHED"
        && observed_at_ns <= now_ns.saturating_add(TRUTH_AHEAD_NS)
        && now_ns <= observed_at_ns.saturating_add(TRUTH_MAX_AGE_NS)
}

fn code(text: &str) -> Cell {
    Ok(Value::Code(text.to_owned()))
}

/// `truth_state` (module doc).
/// A state other than `MATCHED` keeps the row's own state and window
/// ([`TruthExplanation`]).
pub(super) fn truth_state(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    let rows = ctx
        .sources
        .broker_truth()
        .ok_or_else(|| not_produced("broker_truth"))?;
    let Some(stamp) = rows.get(&(subject.market, subject.instrument.clone())) else {
        return code("MISSING");
    };
    let state = match stamp.state.as_str() {
        "MATCHED" if truth_admits_new_risk("MATCHED", stamp.observed_ns, ctx.as_of) => "MATCHED",
        "MATCHED" => "LAPSED",
        "DIVERGED_UNKNOWN" => "DIVERGED",
        "RECOVERING" => "RECOVERING",
        _ => "UNREADABLE",
    };
    if state != "MATCHED" {
        ctx.memo.truth.borrow_mut().insert(
            i,
            TruthExplanation {
                state: stamp.state.clone(),
                observed_ns: stamp.observed_ns,
                valid_until_ns: stamp.valid_until_ns,
            },
        );
    }
    code(state)
}

/// `quote_state` (module doc).
/// A state other than `USABLE` keeps the quote's instant, the accepted age and its quality
/// ([`QuoteExplanation`]).
pub(super) fn quote_state(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    let Some(quote) = ctx.sources.quote(subject.market, &subject.instrument) else {
        return code("ABSENT");
    };
    let max_age = ctx
        .sources
        .quote_max_age_ns()
        .ok_or_else(|| undefined("quote_state", "no_quote_max_age"))?;
    let age = i128::from(ctx.as_of) - i128::from(quote.as_of_ns);
    let state = if age < 0 {
        "AHEAD"
    } else if age > i128::from(max_age) {
        "STALE"
    } else if quote.quality != Quality::Healthy {
        "UNHEALTHY"
    } else {
        "USABLE"
    };
    if state != "USABLE" {
        ctx.memo.quote.borrow_mut().insert(
            i,
            QuoteExplanation {
                as_of_ns: quote.as_of_ns,
                max_age_ns: max_age,
                quality: quote.quality,
            },
        );
    }
    code(state)
}

/// `vi_state` (module doc).
/// `RESUMING` keeps the instant its clear run started ([`ViExplanation`]).
pub(super) fn vi_state(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    if subject.market != MarketId::Kr {
        return code("CLEAR");
    }
    match ctx
        .sources
        .vi(subject.market, &subject.instrument)
        .ok_or_else(|| missing("vi_state"))?
    {
        ViSource::NoSource => code("NO_SOURCE"),
        ViSource::LakeUnreadable => code("LAKE_UNREADABLE"),
        ViSource::Rows(rows) => {
            let (state, clear_since) = vi_code(rows, ctx.as_of);
            if let Some(clear_since_ns) = clear_since {
                ctx.memo
                    .vi
                    .borrow_mut()
                    .insert(i, ViExplanation { clear_since_ns });
            }
            code(state)
        }
    }
}

/// The VI state `rows` say at `at_ns` (module doc), with the start of the clear run for
/// `RESUMING`.
fn vi_code(rows: &[ViObservation], at_ns: i64) -> (&'static str, Option<i64>) {
    let mut seen: BTreeMap<i64, (u32, ViObserved)> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.available_ns <= at_ns) {
        let entry = seen
            .entry(row.ts_ns)
            .or_insert((row.revision, row.observed));
        if row.revision >= entry.0 {
            *entry = (row.revision, row.observed);
        }
    }
    let observed: Vec<(i64, ViObserved)> = seen
        .into_iter()
        .map(|(ts, (_, state))| (ts, state))
        .collect();
    let Some(&(newest_ns, newest)) = observed.last() else {
        return ("NO_OBSERVATION", None);
    };
    if at_ns.saturating_sub(newest_ns) > VI_MAX_AGE_NS {
        return ("STALE", None);
    }
    match newest {
        ViObserved::Unreadable => ("UNREADABLE", None),
        ViObserved::Active => ("ACTIVE", None),
        ViObserved::Clear => {
            let mut start = newest_ns;
            for pair in observed.windows(2).rev() {
                let [(before_ns, before), (after_ns, _)] = pair else {
                    break;
                };
                if *before != ViObserved::Clear || !vi_run_continues(*before_ns, *after_ns) {
                    break;
                }
                start = *before_ns;
            }
            if at_ns.saturating_sub(start) < VI_RESUME_NS {
                ("RESUMING", Some(start))
            } else {
                ("CLEAR", None)
            }
        }
    }
}

/// `designation_state` (module doc); the blocks or the reason are the explanation's (A16's hold
/// details — the tag's `designation_of` text, without the observation instant the fields do not
/// carry).
pub(super) fn designation_state(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    if subject.market != MarketId::Kr {
        return code("CLEAR");
    }
    let (state, explanation) = match ctx
        .sources
        .designation(subject.market, &subject.instrument)
        .ok_or_else(|| missing("kr_designation"))?
    {
        DesignationSource::NoSource => (
            "NO_SOURCE",
            Some(DesignationExplanation {
                blocks: Vec::new(),
                unknown: Some("no kr_status source: no features lake or no master id".to_owned()),
            }),
        ),
        DesignationSource::NoObservation => (
            "NO_OBSERVATION",
            Some(DesignationExplanation {
                blocks: Vec::new(),
                unknown: Some("no kr_status answer since the session began".to_owned()),
            }),
        ),
        DesignationSource::Fields(values) => match classify_features(*values) {
            Designation::Blocked { blocks, .. } => (
                "BLOCKED",
                Some(DesignationExplanation {
                    blocks: blocks.iter().map(|block| block.code()).collect(),
                    unknown: None,
                }),
            ),
            Designation::Clear { .. } => ("CLEAR", None),
            Designation::Unknown {
                missing,
                unknown_codes,
            } => (
                "UNKNOWN",
                Some(DesignationExplanation {
                    blocks: Vec::new(),
                    unknown: Some(format!(
                        "the kr_status observation cannot decide: missing {missing:?}, outside \
                         the table {unknown_codes:?}"
                    )),
                }),
            ),
        },
    };
    if let Some(explanation) = explanation {
        ctx.memo.designation.borrow_mut().insert(i, explanation);
    }
    code(state)
}

#[cfg(test)]
mod tests {
    use stock_domain::market::MarketId;
    use stock_domain::quality::Quality;
    use stock_strategy::eval::Column;

    use super::super::fixtures::lot;
    use super::TRUTH_MAX_AGE_NS;
    use crate::anchors::Subject;
    use crate::catalogue::spec;
    use crate::sources::{
        DesignationSource, QuoteObservation, TruthStamp, ViObservation, ViObserved, ViSource,
    };
    use crate::{AsOf, ColumnKind, FeatureLayer, Sources};

    const S: i64 = 1_000_000_000;

    fn subject(market: MarketId, instrument: &str) -> Subject {
        let mut subject = lot(0);
        subject.market = market;
        subject.instrument = instrument.to_owned();
        subject
    }

    /// `name`'s code of each of `instruments` (KR, `US:` prefixed for US), or its cause; every
    /// code one of the column's closed set.
    fn codes(sources: &Sources, name: &str, instruments: &[&str], at: i64) -> Vec<String> {
        let subjects: Vec<Subject> = instruments
            .iter()
            .map(|i| match i.strip_prefix("US:") {
                Some(us) => subject(MarketId::Us, us),
                None => subject(MarketId::Kr, i),
            })
            .collect();
        let (columns, causes) = FeatureLayer::new(sources.clone())
            .subject_columns(&[name], &subjects, AsOf::at(at))
            .expect("supply");
        let Column::Code(values) = &columns[0].1 else {
            panic!("{name} is a code column");
        };
        let Some(ColumnKind::Code(Some(set))) = spec(name).map(|s| s.kind) else {
            panic!("{name} has a closed set");
        };
        values
            .iter()
            .enumerate()
            .map(|(i, value)| match value {
                Some(code) => {
                    assert!(set.contains(&code.as_str()), "{code} not of {name}");
                    code.clone()
                }
                None => causes[&(name.to_owned(), i)].clone(),
            })
            .collect()
    }

    #[test]
    fn truth_state_reads_the_reconciliation_row_and_its_window() {
        let mut sources = Sources::default();
        assert_eq!(
            codes(&sources, "truth_state", &["A"], 100),
            ["INPUT_NOT_PRODUCED{input=broker_truth}"],
            "a view read without rows is no state"
        );
        let stamp = |state: &str, observed_ns, valid_until_ns| TruthStamp {
            state: state.to_owned(),
            observed_ns,
            valid_until_ns,
        };
        sources.set_broker_truth([
            (MarketId::Kr, "A".to_owned(), stamp("MATCHED", 50, 100)),
            (
                MarketId::Kr,
                "B".to_owned(),
                stamp("MATCHED", 99 - TRUTH_MAX_AGE_NS, 100 - TRUTH_MAX_AGE_NS),
            ),
            (
                MarketId::Kr,
                "C".to_owned(),
                stamp("DIVERGED_UNKNOWN", 50, 200),
            ),
            (MarketId::Kr, "D".to_owned(), stamp("RECOVERING", 50, 200)),
            (MarketId::Kr, "E".to_owned(), stamp("LAGGING", 50, 200)),
        ]);
        assert_eq!(
            codes(
                &sources,
                "truth_state",
                &["A", "B", "C", "D", "E", "F"],
                100
            ),
            [
                "MATCHED",
                "LAPSED",
                "DIVERGED",
                "RECOVERING",
                "UNREADABLE",
                "MISSING"
            ]
        );
    }

    #[test]
    fn quote_state_decides_future_then_age_then_quality() {
        let mut sources = Sources::default();
        let quote = |quality, as_of_ns| QuoteObservation { quality, as_of_ns };
        sources.set_quote(MarketId::Kr, "A", quote(Quality::Healthy, 70 * S));
        sources.set_quote(MarketId::Kr, "B", quote(Quality::Healthy, 101 * S));
        sources.set_quote(MarketId::Kr, "C", quote(Quality::Healthy, 69 * S));
        sources.set_quote(MarketId::Kr, "D", quote(Quality::Degraded, 90 * S));
        assert_eq!(
            codes(&sources, "quote_state", &["Z", "A"], 100 * S),
            [
                "ABSENT",
                "FEATURE_UNDEFINED{feature=quote_state,why=no_quote_max_age}"
            ]
        );
        sources.set_quote_max_age_ns(30 * S);
        assert_eq!(
            codes(&sources, "quote_state", &["Z", "A", "B", "C", "D"], 100 * S),
            ["ABSENT", "USABLE", "AHEAD", "STALE", "UNHEALTHY"],
            "30 s old is usable, 31 s stale"
        );
    }

    #[test]
    fn vi_state_reads_the_answers_knowable_now() {
        let row = |ts: i64, revision, observed| ViObservation {
            ts_ns: ts * S,
            available_ns: ts * S,
            revision,
            observed,
        };
        let mut sources = Sources::default();
        // A cleared 20 s ago after an active answer; B's clear run started 90 s ago (answers
        // every 20 s); C's newest answer is 40 s old; D's newest is a revision that reads it
        // active; E answered nothing yet.
        sources.set_vi(
            MarketId::Kr,
            "A",
            ViSource::Rows(vec![
                row(70, 0, ViObserved::Active),
                row(80, 0, ViObserved::Clear),
                row(100, 0, ViObserved::Clear),
            ]),
        );
        sources.set_vi(
            MarketId::Kr,
            "B",
            ViSource::Rows(
                (0..5)
                    .map(|i| row(10 + 20 * i, 0, ViObserved::Clear))
                    .collect(),
            ),
        );
        sources.set_vi(
            MarketId::Kr,
            "C",
            ViSource::Rows(vec![row(60, 0, ViObserved::Clear)]),
        );
        sources.set_vi(
            MarketId::Kr,
            "D",
            ViSource::Rows(vec![
                row(95, 0, ViObserved::Clear),
                row(95, 1, ViObserved::Active),
            ]),
        );
        sources.set_vi(
            MarketId::Kr,
            "E",
            ViSource::Rows(vec![row(150, 0, ViObserved::Active)]),
        );
        sources.set_vi(MarketId::Kr, "F", ViSource::NoSource);
        assert_eq!(
            codes(
                &sources,
                "vi_state",
                &["A", "B", "C", "D", "E", "F", "US:X"],
                100 * S
            ),
            [
                "RESUMING",
                "CLEAR",
                "STALE",
                "ACTIVE",
                "NO_OBSERVATION",
                "NO_SOURCE",
                "CLEAR"
            ]
        );
        assert_eq!(
            codes(&sources, "vi_state", &["G"], 100 * S),
            ["INPUT_MISSING{input=vi_state}"]
        );
    }

    /// 2026-09-22 (a Tuesday) at `h:m:s` Seoul.
    fn kst(h: i64, m: i64, s: i64) -> i64 {
        (1_790_002_800 + h * 3600 + m * 60 + s) * S
    }

    /// A clear run bridges 90 s between two answers only when both lie in 09:01:00–15:15:00
    /// Seoul (the measured window, both ends in); elsewhere, and over 90 s, 30 s.
    #[test]
    fn a_clear_run_bridges_90_s_inside_the_measured_window_only() {
        use super::vi_run_continues;
        let cases = [
            ((10, 0, 0), (10, 0, 30), true, "30 s anywhere"),
            ((10, 0, 0), (10, 1, 30), true, "90 s inside"),
            ((10, 0, 0), (10, 1, 31), false, "91 s"),
            ((9, 1, 0), (9, 2, 0), true, "from the window's first second"),
            ((9, 0, 30), (9, 1, 30), false, "60 s from before 09:01"),
            ((8, 59, 0), (9, 1, 30), false, "08:59 to 09:01:30"),
            ((8, 59, 0), (8, 59, 30), true, "30 s before the window"),
            (
                (15, 14, 0),
                (15, 15, 0),
                true,
                "to the window's last second",
            ),
            ((15, 14, 30), (15, 15, 30), false, "60 s past 15:15"),
            ((15, 14, 50), (15, 15, 20), true, "30 s across 15:15"),
        ];
        for ((h0, m0, s0), (h1, m1, s1), keeps, why) in cases {
            assert_eq!(
                vi_run_continues(kst(h0, m0, s0), kst(h1, m1, s1)),
                keeps,
                "{why}"
            );
        }
    }

    /// The layer's `vi_state` over answers 40 s apart (the poll's 2026-10-30 spacing): inside the
    /// window the run stands and the instrument reads `CLEAR`; a run reaching past 15:15 restarts
    /// at the first answer after it.
    #[test]
    fn vi_state_keeps_a_40_s_spaced_run_inside_the_window() {
        let clear_at = |at: &[i64]| {
            ViSource::Rows(
                at.iter()
                    .map(|ts| ViObservation {
                        ts_ns: *ts,
                        available_ns: *ts,
                        revision: 0,
                        observed: ViObserved::Clear,
                    })
                    .collect(),
            )
        };
        let mut sources = Sources::default();
        sources.set_vi(
            MarketId::Kr,
            "W",
            clear_at(&[kst(10, 0, 0), kst(10, 0, 40), kst(10, 1, 20), kst(10, 2, 0)]),
        );
        sources.set_vi(
            MarketId::Kr,
            "L",
            clear_at(&[
                kst(15, 13, 0),
                kst(15, 13, 40),
                kst(15, 14, 20),
                kst(15, 15, 0),
                kst(15, 15, 40),
            ]),
        );
        assert_eq!(
            codes(&sources, "vi_state", &["W"], kst(10, 2, 0)),
            ["CLEAR"]
        );
        assert_eq!(
            codes(&sources, "vi_state", &["L"], kst(15, 15, 0)),
            ["CLEAR"],
            "120 s of run up to 15:15:00"
        );
        assert_eq!(
            codes(&sources, "vi_state", &["L"], kst(15, 15, 40)),
            ["RESUMING"],
            "15:15:40 is past the window: 40 s from 15:15:00 breaks the run"
        );
    }

    /// The explanation keeps the facts a state that is not clear read (de B4): the truth row's
    /// own state and window, the quote's instant, accepted age and quality, the VI clear run's
    /// start; none for `MATCHED`, `MISSING`, `USABLE`, `ABSENT` or `CLEAR`.
    #[test]
    fn a_state_that_is_not_clear_explains_its_facts() {
        use crate::supply::{QuoteExplanation, TruthExplanation, ViExplanation};

        let mut sources = Sources::default();
        sources.set_broker_truth([
            (
                MarketId::Kr,
                "A".to_owned(),
                TruthStamp {
                    state: "MATCHED".to_owned(),
                    // Older than TRUTH_MAX_AGE_NS at 100 s: lapsed.
                    observed_ns: 99 * S - TRUTH_MAX_AGE_NS,
                    valid_until_ns: 99 * S,
                },
            ),
            (
                MarketId::Kr,
                "B".to_owned(),
                TruthStamp {
                    state: "MATCHED".to_owned(),
                    observed_ns: 50 * S,
                    valid_until_ns: 200 * S,
                },
            ),
        ]);
        sources.set_quote_max_age_ns(30 * S);
        sources.set_quote(
            MarketId::Kr,
            "A",
            QuoteObservation {
                quality: Quality::Degraded,
                as_of_ns: 90 * S,
            },
        );
        sources.set_quote(
            MarketId::Kr,
            "B",
            QuoteObservation {
                quality: Quality::Healthy,
                as_of_ns: 90 * S,
            },
        );
        let row = |ts: i64, observed| ViObservation {
            ts_ns: ts * S,
            available_ns: ts * S,
            revision: 0,
            observed,
        };
        sources.set_vi(
            MarketId::Kr,
            "A",
            ViSource::Rows(vec![
                row(70, ViObserved::Active),
                row(80, ViObserved::Clear),
                row(100, ViObserved::Clear),
            ]),
        );
        sources.set_vi(
            MarketId::Kr,
            "B",
            ViSource::Rows(vec![row(100, ViObserved::Clear)]),
        );
        let subjects = [subject(MarketId::Kr, "A"), subject(MarketId::Kr, "B")];
        let supply = FeatureLayer::new(sources)
            .supply(
                &["truth_state", "quote_state", "vi_state"],
                &subjects,
                AsOf::at(100 * S),
            )
            .expect("supply");
        let a = supply.explanation(0).expect("A is not clear");
        assert_eq!(
            a.truth,
            Some(TruthExplanation {
                state: "MATCHED".to_owned(),
                observed_ns: 99 * S - TRUTH_MAX_AGE_NS,
                valid_until_ns: 99 * S,
            })
        );
        assert_eq!(
            a.quote,
            Some(QuoteExplanation {
                as_of_ns: 90 * S,
                max_age_ns: 30 * S,
                quality: Quality::Degraded,
            })
        );
        assert_eq!(
            a.vi,
            Some(ViExplanation {
                clear_since_ns: 80 * S
            })
        );
        // B: MATCHED inside its window, a usable quote, a single clear answer 0 s ago — which
        // starts a run, so RESUMING with the run starting at it.
        let b = supply.explanation(1).expect("B resumes");
        assert_eq!((b.truth.as_ref(), b.quote), (None, None));
        assert_eq!(
            b.vi,
            Some(ViExplanation {
                clear_since_ns: 100 * S
            })
        );
    }

    #[test]
    fn designation_state_classifies_the_fields() {
        let mut sources = Sources::default();
        let fields = |iscd: f64, warn: f64, flags: [f64; 3]| {
            DesignationSource::Fields([
                Some(iscd),
                Some(warn),
                Some(flags[0]),
                Some(flags[1]),
                Some(flags[2]),
            ])
        };
        sources.set_designation(MarketId::Kr, "A", fields(0.0, 1.0, [0.0; 3]));
        sources.set_designation(MarketId::Kr, "B", fields(58.0, 0.0, [0.0; 3]));
        sources.set_designation(MarketId::Kr, "C", fields(0.0, 0.0, [0.0, 0.0, 1.0]));
        sources.set_designation(
            MarketId::Kr,
            "D",
            DesignationSource::Fields([Some(0.0), None, Some(0.0), Some(0.0), Some(0.0)]),
        );
        sources.set_designation(MarketId::Kr, "E", DesignationSource::NoObservation);
        assert_eq!(
            codes(
                &sources,
                "designation_state",
                &["A", "B", "C", "D", "E", "US:X"],
                1
            ),
            [
                "CLEAR",
                "BLOCKED",
                "BLOCKED",
                "UNKNOWN",
                "NO_OBSERVATION",
                "CLEAR"
            ],
            "a caution notice is clear; a halt and a management flag block; a missing field is unknown"
        );
        let subjects: Vec<Subject> = ["A", "B", "D", "E"]
            .iter()
            .map(|i| subject(MarketId::Kr, i))
            .collect();
        let supplied = FeatureLayer::new(sources)
            .supply(&["designation_state"], &subjects, AsOf::at(1))
            .expect("supply");
        let explained = |i: usize| supplied.explanation(i).and_then(|e| e.designation.clone());
        assert_eq!(explained(0), None, "clear explains nothing");
        let blocked = explained(1).expect("blocked");
        let stock_data::kr_status::Designation::Blocked { blocks, .. } =
            stock_data::kr_status::classify_features([
                Some(58.0),
                Some(0.0),
                Some(0.0),
                Some(0.0),
                Some(0.0),
            ])
        else {
            panic!("a halt blocks");
        };
        assert_eq!(
            blocked.blocks,
            blocks.iter().map(|block| block.code()).collect::<Vec<_>>()
        );
        assert!(
            explained(2)
                .and_then(|e| e.unknown)
                .is_some_and(|why| why.starts_with("the kr_status observation cannot decide"))
        );
        assert_eq!(
            explained(3).and_then(|e| e.unknown).as_deref(),
            Some("no kr_status answer since the session began")
        );
    }
}
