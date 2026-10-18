//! A subject's disclosures (`stock_strategy::disclosure`; the runner's `disclosure.rs` entry gate
//! and `ExitMemo`, one reading each):
//!
//! * `disclosure_gate` — `STRATEGY.md` §5-1 A11 for new risk (`entry_gate_polled`): `CLEAR`,
//!   `BLOCKED` (a block filing in the 90-day window, the date feed's or a usable polled one) or
//!   `UNKNOWN` (the date feed cannot show the window clear — the planner's `DATA_NOT_READY`, why in
//!   the explanation).
//! * `adverse_disclosure` — §7-1 ⑤ for a held lot entered on its `entry_date`
//!   (`exit_trigger_polled`): an exit filing since the entry. No date feed and no polled hit cannot
//!   say (the tag never fired on it).
//! * `disclosure_freeze` — §4-1 약화 · §7-1c (`freeze_trigger_polled`): a 감자·유증 filing since the
//!   entry freezes the lot's new legs, by the exit's rules.
//! * `adverse_reduce_filing` — FLOW-1018 §1-5 (`reduce_trigger_polled`): a 감자·불성실공시·유증·CB/BW
//!   filing since the entry the lot has not trimmed on (`SubjectAnchors::adverse_reduced`) — a
//!   third of the lot, once per filing, by the exit's rules. The US offering forms reach it only
//!   when the runner supplies them (today its SEC events are the 8-Ks: an 8-K 3.02 / 3.03 reads
//!   as 유증 / 감자).
//!
//! The date feed: KR the admissible `acc_inputs.v1` snapshot's list of the instrument; the US its
//! 8-Ks, complete over what its knowable SEC fetch receipts read ([`us_feed`], the runner's). The
//! US exit and freeze read that feed too: the tag read the polled 8-Ks alone, unknown without a
//! hit — a hit is the same, a window the receipts cover now says false. The polled filings (KR
//! `dart_list_poll`, the US 8-Ks) are usable from their first sight, the same session. The
//! decision day is the instant's market-local date and the last session before it
//! (`Sources::set_sessions`). The entry instant is not kept (`entered_at_ns` none, as the tag).
//! The filing each verdict fires on, with the source read, is the explanation's.

use std::borrow::Cow;

use chrono::NaiveDate;
use stock_data::calendar::session::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{DecisionDay, Feed, Input};
use stock_strategy::disclosure::{
    self, EntryGate, ExitTrigger, FreezeTrigger, Hit, PolledFiling, ReduceTrigger,
};

use super::{Cell, Ctx, Value, input_state, missing, undefined};
use crate::anchors::Subject;
use crate::sources::{DisclosureFeed, SecReceipt};
use crate::supply::DisclosureExplanation;

/// The source a KR hit the poll holds names.
pub const POLL_SOURCE: &str = "dart_list_poll";
/// The source a US hit or reading names.
pub const SEC_SOURCE: &str = "sec_8k_events";

/// What one subject's verdicts read.
struct Reading<'a> {
    market: MarketId,
    feed: Cow<'a, Input<Feed<Disclosure>>>,
    /// The KR snapshot read (its id).
    snapshot: Option<&'a str>,
    /// The feed is the SEC receipts'.
    sec: bool,
    polled: &'a [PolledFiling],
    day: DecisionDay,
}

impl Reading<'_> {
    /// The source a hit names: the SEC events in the US, the poll when it holds the filing, else
    /// the snapshot read.
    fn source_of(&self, hit: &Hit) -> String {
        if self.sec {
            SEC_SOURCE
        } else if self.polled.iter().any(|filing| filing.filing == hit.filing) {
            POLL_SOURCE
        } else {
            self.snapshot.unwrap_or(POLL_SOURCE)
        }
        .to_owned()
    }

    /// The gate's why, named by the source read.
    fn named(&self, why: String) -> String {
        match (self.sec, self.snapshot) {
            (true, _) => format!("{SEC_SOURCE}: {why}"),
            (false, Some(snapshot)) => format!("{snapshot}: {why}"),
            (false, None) => why,
        }
    }

    /// The cause of a lot verdict the feed cannot decide.
    fn unknown(&self, feature: &str) -> String {
        match self.feed.as_ref() {
            Input::Missing(_) => missing("disclosures"),
            Input::Unsupported(_) => {
                input_state("disclosures", Quality::Unsupported, self.market, 0)
                    .unwrap_or_else(|| missing("disclosures"))
            }
            Input::Present(_) => undefined(feature, "window"),
        }
    }
}

/// The decision day of the supply's instant in `market`: its local date and the last session
/// before it.
fn decision_day(ctx: &Ctx<'_>, market: MarketId) -> Result<DecisionDay, String> {
    let tz = market_tz(market);
    let date = local_datetime(ctx.as_of, tz).date_naive();
    let previous_session = ctx
        .sources
        .sessions(market)
        .ok_or_else(|| missing("sessions"))?
        .iter()
        .rev()
        .map(|(start, _)| local_datetime(*start, tz).date_naive())
        .find(|day| *day < date)
        .ok_or_else(|| missing("sessions"))?;
    Ok(DecisionDay {
        date,
        previous_session,
    })
}

fn reading<'a>(ctx: &Ctx<'a>, subject: &Subject) -> Result<Reading<'a>, String> {
    let source = ctx
        .sources
        .disclosures(subject.market, &subject.instrument)
        .ok_or_else(|| missing("disclosures"))?;
    let day = decision_day(ctx, subject.market)?;
    let (feed, snapshot, sec) = match &source.feed {
        DisclosureFeed::Snapshot { id, feed } => (Cow::Borrowed(feed), Some(id.as_str()), false),
        DisclosureFeed::NoSnapshot(why) => (Cow::Owned(Input::Missing(why.clone())), None, false),
        DisclosureFeed::SecReceipts(receipts) => (
            Cow::Owned(us_feed(&source.polled, receipts, ctx.as_of)),
            None,
            true,
        ),
    };
    Ok(Reading {
        market: subject.market,
        feed,
        snapshot,
        sec,
        polled: &source.polled,
        day,
    })
}

/// The US date feed of the A11 window: the instrument's 8-Ks usable at `at_ns`, complete over the
/// union of what its knowable fetch receipts read — a receipt reads from its `since` (its
/// truncated list's oldest acceptance, when that is later) through the US day before its fetch —
/// merged where they touch, the run that reaches latest. No receipt = missing (why).
pub(crate) fn us_feed(
    sec: &[PolledFiling],
    receipts: &[SecReceipt],
    at_ns: i64,
) -> Input<Feed<Disclosure>> {
    let tz = market_tz(MarketId::Us);
    let local = |at: i64| local_datetime(at, tz).date_naive();
    let mut spans: Vec<(NaiveDate, NaiveDate)> = receipts
        .iter()
        .filter(|receipt| receipt.knowable_ns <= at_ns)
        .filter_map(|receipt| {
            let mut from = receipt.since;
            if receipt.truncated
                && let Some(oldest) = receipt.recent_from_ns
            {
                from = from.max(local(oldest).succ_opt()?);
            }
            let through = local(receipt.fetched_at_ns).pred_opt()?;
            (from <= through).then_some((from, through))
        })
        .collect();
    if spans.is_empty() {
        return Input::Missing(format!(
            "no SEC fetch receipt of the filer is knowable at {at_ns} (SB-54) — the 8-K list's \
             coverage is unstated"
        ));
    }
    spans.sort();
    let mut runs: Vec<(NaiveDate, NaiveDate)> = Vec::new();
    for (from, through) in spans {
        match runs.last_mut() {
            Some(run) if from <= run.1.succ_opt().unwrap_or(run.1) => run.1 = run.1.max(through),
            _ => runs.push((from, through)),
        }
    }
    let Some((complete_from, complete_through)) =
        runs.into_iter().max_by_key(|(_, through)| *through)
    else {
        return Input::Missing("no SEC fetch receipt span".to_owned());
    };
    Input::Present(Feed {
        complete_from,
        complete_through,
        records: sec
            .iter()
            .filter(|filing| filing.available_at_ns <= at_ns)
            .map(|filing| Disclosure {
                date: filing.date,
                title: filing.title.clone(),
                filing: filing.filing.clone(),
            })
            .collect(),
        quality: Quality::Healthy,
    })
}

/// Records what subject `i`'s verdict read (the explanation's).
fn note(ctx: &Ctx<'_>, i: usize, write: impl FnOnce(&mut DisclosureExplanation)) {
    write(ctx.memo.disclosure.borrow_mut().entry(i).or_default());
}

/// `disclosure_gate` (module doc).
pub(super) fn disclosure_gate(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    let read = reading(ctx, subject)?;
    let code = match disclosure::entry_gate_polled(&read.feed, read.polled, read.day, ctx.as_of) {
        EntryGate::Clear => "CLEAR",
        EntryGate::Blocked(hit) => {
            let source = read.source_of(&hit);
            note(ctx, i, |explanation| {
                explanation.blocked = Some((source, hit))
            });
            "BLOCKED"
        }
        EntryGate::Unknown(why) => {
            let why = read.named(why);
            note(ctx, i, |explanation| explanation.unknown = Some(why));
            "UNKNOWN"
        }
    };
    Ok(Value::Code(code.to_owned()))
}

/// `adverse_disclosure` (module doc).
pub(super) fn adverse_disclosure(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    let read = reading(ctx, subject)?;
    let entered = subject.anchors.entry_date;
    match disclosure::exit_trigger_polled(
        &read.feed,
        read.polled,
        read.day,
        entered,
        None,
        ctx.as_of,
    ) {
        ExitTrigger::Exit(hit) => {
            let source = read.source_of(&hit);
            note(ctx, i, |explanation| explanation.exit = Some((source, hit)));
            Ok(Value::Bool(true))
        }
        ExitTrigger::None => Ok(Value::Bool(false)),
        ExitTrigger::Unknown(_) => Err(read.unknown("adverse_disclosure")),
    }
}

/// `disclosure_freeze` (module doc).
pub(super) fn disclosure_freeze(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    let read = reading(ctx, subject)?;
    let entered = subject.anchors.entry_date;
    match disclosure::freeze_trigger_polled(
        &read.feed,
        read.polled,
        read.day,
        entered,
        None,
        ctx.as_of,
    ) {
        FreezeTrigger::Freeze(hit) => {
            let source = read.source_of(&hit);
            note(ctx, i, |explanation| {
                explanation.freeze = Some((source, hit))
            });
            Ok(Value::Bool(true))
        }
        FreezeTrigger::None => Ok(Value::Bool(false)),
        FreezeTrigger::Unknown(_) => Err(read.unknown("disclosure_freeze")),
    }
}

/// `adverse_reduce_filing` (module doc).
pub(super) fn adverse_reduce_filing(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    let read = reading(ctx, subject)?;
    let entered = subject.anchors.entry_date;
    match disclosure::reduce_trigger_polled(
        &read.feed,
        read.polled,
        read.day,
        (entered, None),
        ctx.as_of,
        &subject.anchors.adverse_reduced,
    ) {
        ReduceTrigger::Reduce(hit) => {
            let source = read.source_of(&hit);
            note(ctx, i, |explanation| {
                explanation.reduce = Some((source, hit))
            });
            Ok(Value::Bool(true))
        }
        ReduceTrigger::None => Ok(Value::Bool(false)),
        ReduceTrigger::Unknown(_) => Err(read.unknown("adverse_reduce_filing")),
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use stock_domain::market::MarketId;
    use stock_domain::quality::Quality;
    use stock_strategy::accumulate::thesis::Disclosure;
    use stock_strategy::accumulate::{Feed, Input};
    use stock_strategy::disclosure::PolledFiling;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::{DAY, lot};
    use super::{POLL_SOURCE, SEC_SOURCE};
    use crate::anchors::Subject;
    use crate::sources::{DisclosureFeed, DisclosureSource, SecReceipt};
    use crate::{AsOf, FeatureLayer, Sources, Supply};

    const HOUR: i64 = 3_600_000_000_000;
    /// 1970-04-11 10:00 KST.
    const KR_NOW: i64 = 100 * DAY + HOUR;
    /// 1970-04-11 10:00 New York.
    const US_NOW: i64 = 100 * DAY + 15 * HOUR;

    fn date(month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(1970, month, day).expect("date")
    }

    fn year_before() -> NaiveDate {
        NaiveDate::from_ymd_opt(1969, 1, 1).expect("date")
    }

    /// A snapshot `acc-1` listing `records` (date, title, filing), complete from 1969-01-01
    /// through the session before the decision day.
    fn snapshot(records: &[(NaiveDate, &str, &str)]) -> DisclosureFeed {
        DisclosureFeed::Snapshot {
            id: "acc-1".to_owned(),
            feed: Input::Present(Feed {
                complete_from: year_before(),
                complete_through: date(4, 10),
                records: records
                    .iter()
                    .map(|(date, title, filing)| Disclosure {
                        date: *date,
                        title: (*title).to_owned(),
                        filing: (*filing).to_owned(),
                    })
                    .collect(),
                quality: Quality::Healthy,
            }),
        }
    }

    /// A lot of `instrument` entered 1970-04-01.
    fn entered(market: MarketId, instrument: &str) -> Subject {
        let mut subject = lot(0);
        subject.market = market;
        subject.instrument = instrument.to_owned();
        subject.anchors.entry_date = Some(date(4, 1));
        subject
    }

    /// The sessions of days 90–100 (from each day's start, `offset` into it).
    fn sessions(sources: &mut Sources, market: MarketId, offset: i64) {
        sources.set_sessions(
            market,
            (90..=100)
                .map(|d| (d * DAY + offset, d * DAY + offset + 6 * HOUR))
                .collect(),
        );
    }

    fn supply(sources: Sources, subjects: &[Subject], at: i64) -> Supply {
        FeatureLayer::new(sources)
            .supply(
                &["disclosure_gate", "adverse_disclosure", "disclosure_freeze"],
                subjects,
                AsOf::at(at),
            )
            .expect("supply")
    }

    /// Each subject's `disclosure_gate` code, or its cause.
    fn gates(supply: &Supply, subjects: usize) -> Vec<Result<String, String>> {
        let Column::Code(codes) = &supply.columns[0].1 else {
            panic!("a code column");
        };
        (0..subjects)
            .map(|i| {
                codes[i]
                    .clone()
                    .ok_or_else(|| supply.causes[&("disclosure_gate".to_owned(), i)].clone())
            })
            .collect()
    }

    fn truths(supply: &Supply, column: usize, subjects: usize) -> Vec<Result<bool, String>> {
        let (name, Column::Bool(words)) = &supply.columns[column] else {
            panic!("a truth column");
        };
        (0..subjects)
            .map(|i| {
                Kleene::<u64>::lane(words, i)
                    .ok_or_else(|| supply.causes[&(name.clone(), i)].clone())
            })
            .collect()
    }

    fn ok(codes: &[&str]) -> Vec<Result<String, String>> {
        codes.iter().map(|code| Ok((*code).to_owned())).collect()
    }

    /// KR: the snapshot's 횡령 filing blocks new risk and exits the lot; its 유상증자 filing freezes
    /// it; a polled one blocks and exits the same session; no snapshot and no poll cannot clear nor
    /// say; no input at all is missing.
    #[test]
    fn the_kr_verdicts_read_the_snapshot_and_the_poll() {
        let mut sources = Sources::default();
        sessions(&mut sources, MarketId::Kr, 0);
        let mut set = |instrument: &str, feed: DisclosureFeed, polled: Vec<PolledFiling>| {
            sources.set_disclosures(MarketId::Kr, instrument, DisclosureSource { feed, polled });
        };
        set(
            "000001",
            snapshot(&[(date(4, 5), "횡령·배임혐의발생", "A1")]),
            Vec::new(),
        );
        set(
            "000002",
            snapshot(&[(date(4, 5), "유상증자결정", "B1")]),
            Vec::new(),
        );
        set(
            "000003",
            DisclosureFeed::NoSnapshot("no snapshot".to_owned()),
            vec![PolledFiling {
                date: date(4, 11),
                filing: "C1".to_owned(),
                title: "횡령·배임혐의발생".to_owned(),
                available_at_ns: KR_NOW - HOUR / 2,
            }],
        );
        set(
            "000004",
            DisclosureFeed::NoSnapshot("no snapshot".to_owned()),
            Vec::new(),
        );
        let subjects: Vec<Subject> = ["000001", "000002", "000003", "000004", "000005"]
            .iter()
            .map(|instrument| entered(MarketId::Kr, instrument))
            .collect();
        let supplied = supply(sources, &subjects, KR_NOW);
        let missing = "INPUT_MISSING{input=disclosures}".to_owned();
        let mut expected = ok(&["BLOCKED", "CLEAR", "BLOCKED", "UNKNOWN"]);
        expected.push(Err(missing.clone()));
        assert_eq!(gates(&supplied, 5), expected);
        assert_eq!(
            truths(&supplied, 1, 5),
            [
                Ok(true),
                Ok(false),
                Ok(true),
                Err(missing.clone()),
                Err(missing.clone())
            ]
        );
        assert_eq!(
            truths(&supplied, 2, 5),
            [
                Ok(false),
                Ok(true),
                Err(missing.clone()),
                Err(missing.clone()),
                Err(missing)
            ],
            "the poll holds no 감자·유증 filing and no date feed is read: the freeze cannot say"
        );
        let explained = |i: usize| supplied.explanation(i).and_then(|e| e.disclosure.clone());
        let first = explained(0).expect("explained");
        assert_eq!(
            first
                .exit
                .as_ref()
                .map(|(source, hit)| (source.as_str(), hit.filing.as_str())),
            Some(("acc-1", "A1"))
        );
        assert_eq!(
            first.blocked.map(|(source, hit)| (source, hit.filing)),
            Some(("acc-1".to_owned(), "A1".to_owned()))
        );
        assert_eq!(
            explained(1)
                .and_then(|e| e.freeze)
                .map(|(_, hit)| hit.filing),
            Some("B1".to_owned())
        );
        assert_eq!(
            explained(2).and_then(|e| e.exit).map(|(source, _)| source),
            Some(POLL_SOURCE.to_owned())
        );
        assert!(explained(3).and_then(|e| e.unknown).is_some());
    }

    /// FLOW-1018 §1-5: the reduce column reads each filing once — the worst the lot has not
    /// trimmed on (불성실공시 −50 before CB −40), then the next, then none; the exit's filing is
    /// never a trim.
    #[test]
    fn the_reduce_column_reads_each_filing_once() {
        let mut sources = Sources::default();
        sessions(&mut sources, MarketId::Kr, 0);
        sources.set_disclosures(
            MarketId::Kr,
            "000001",
            DisclosureSource {
                feed: snapshot(&[
                    (date(4, 5), "전환사채권발행결정", "R1"),
                    (date(4, 6), "불성실공시법인지정", "R2"),
                    (date(4, 7), "횡령·배임혐의발생", "X1"),
                ]),
                polled: Vec::new(),
            },
        );
        let trimmed = |taken: &[&str]| {
            let mut subject = entered(MarketId::Kr, "000001");
            subject.anchors.adverse_reduced = taken.iter().map(|id| (*id).to_owned()).collect();
            subject
        };
        let subjects = [trimmed(&[]), trimmed(&["R2"]), trimmed(&["R1", "R2"])];
        let supplied = FeatureLayer::new(sources)
            .supply(&["adverse_reduce_filing"], &subjects, AsOf::at(KR_NOW))
            .expect("supply");
        assert_eq!(truths(&supplied, 0, 3), [Ok(true), Ok(true), Ok(false)]);
        let reduce = |i: usize| {
            supplied
                .explanation(i)
                .and_then(|e| e.disclosure.clone())
                .and_then(|e| e.reduce)
                .map(|(source, hit)| (source, hit.filing))
        };
        assert_eq!(reduce(0), Some(("acc-1".to_owned(), "R2".to_owned())));
        assert_eq!(reduce(1), Some(("acc-1".to_owned(), "R1".to_owned())));
        assert_eq!(reduce(2), None);
    }

    /// The US reads its 8-Ks over the window its SEC fetch receipts cover: covered and quiet is
    /// clear and no exit; no receipt cannot clear nor say.
    #[test]
    fn the_us_verdicts_read_the_sec_receipts_coverage() {
        let mut sources = Sources::default();
        sessions(&mut sources, MarketId::Us, 14 * HOUR + HOUR / 2);
        let receipt = SecReceipt {
            since: year_before(),
            truncated: false,
            recent_from_ns: None,
            fetched_at_ns: US_NOW - HOUR,
            knowable_ns: US_NOW - HOUR,
        };
        sources.set_disclosures(
            MarketId::Us,
            "AAA",
            DisclosureSource {
                feed: DisclosureFeed::SecReceipts(vec![receipt]),
                polled: Vec::new(),
            },
        );
        sources.set_disclosures(
            MarketId::Us,
            "BBB",
            DisclosureSource {
                feed: DisclosureFeed::SecReceipts(Vec::new()),
                polled: Vec::new(),
            },
        );
        let subjects = [entered(MarketId::Us, "AAA"), entered(MarketId::Us, "BBB")];
        let supplied = supply(sources, &subjects, US_NOW);
        assert_eq!(gates(&supplied, 2), ok(&["CLEAR", "UNKNOWN"]));
        assert_eq!(
            truths(&supplied, 1, 2),
            [
                Ok(false),
                Err("INPUT_MISSING{input=disclosures}".to_owned())
            ]
        );
        assert!(
            supplied
                .explanation(1)
                .and_then(|e| e.disclosure.clone())
                .and_then(|e| e.unknown)
                .is_some_and(|why| why.starts_with(SEC_SOURCE))
        );
    }
}
