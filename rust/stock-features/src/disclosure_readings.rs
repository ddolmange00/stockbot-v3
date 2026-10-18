//! The disclosure readings of the playbook score: `catalyst_today` (STR-32 §0-2 PB-MOM "촉매 =
//! 당일 공시") and `no_news_window` (weight priors §4-3; lead 46 decision (b), 2026-10-13).
//!
//! The feature layer's (FEAT-SCORE-READINGS ③, lead 2026-10-15; de: the host's copies go in the
//! same switch unit): moved from the host's `composition/disclosure.rs` (`catalyst`,
//! `news_window`, `us_news_window`, `day_covered`, `material_8k`) and the runner's glue with every
//! rule and cause unchanged, over the instrument's disclosure source (`Sources::set_disclosures`:
//! KR the admissible `acc_inputs.v1` snapshot's list or why none is, the US the filer's SEC fetch
//! receipts; the polled filings — KR `dart_list_poll`, the US 8-Ks) and the KR day-list receipts
//! (`Sources::set_kr_list_receipts`). The decision day is the instant's market-local date and the
//! calendar's open day before it (the host's `decision_day`).
//!
//! # Catalyst coverage
//!
//! No filing of the decision day held is a `0` only where a receipt states the day's list read
//! whole (KR a DART day-list receipt of that day, the US an SEC fetch on that US day) — else
//! `DISCLOSURE_DAY_UNREAD`, never a zero.
//!
//! # F4's adverse filings
//!
//! [`adverse_reduce_days`] (FLOW-1018 §1-5): the receipt days of an instrument's filings of the
//! reduce categories usable at the instant, over the same source, for the setups judge's F4
//! (`stock_analysis::scan_setups::f4_context`, the lake's reading of the same filings).

use chrono::{Datelike, NaiveDate};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{DecisionDay, Input};
use stock_strategy::disclosure::{self, Hit, PolledFiling};

use crate::regular_sessions::previous_session;
use crate::score_geometry::{catalyst_today, no_news_window, pullback_start_ns};
use crate::score_inputs::{Missing, Reading};
use crate::sources::{DisclosureFeed, DisclosureSource, ListReceipt, SecReceipt};

/// The source a US hit or a clear reading names: the SEC events and their fetch receipts.
pub const SEC_SOURCE: &str = "sec_8k_events";

/// FLOW-1018 §1-5 — F4's adverse filings of one instrument ([`adverse_reduce_days`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdverseDays {
    /// The receipt days (`Date32`, ascending, once each) of its filings of the reduce categories
    /// (`stock_strategy::disclosure::REDUCE_CATEGORIES`) usable at the instant: a date feed's by
    /// its date, a polled one by the market-local day it was first seen.
    pub days: Vec<i32>,
    /// The day the date feed is complete from (`Date32`); `None` = no date feed (KR no admissible
    /// snapshot, the US no knowable SEC fetch receipt) — no window can be shown without a filing.
    pub since: Option<i32>,
}

/// `day` as Arrow `Date32` (days since 1970-01-01), the setups judge's session days.
fn date32(day: NaiveDate) -> i32 {
    day.num_days_from_ce() - 719_163
}

/// F4's adverse filings of `source`'s instrument in `market` at `at_ns` (module doc, "F4's
/// adverse filings"): the source the gate reads (`Sources::set_disclosures`) — KR the admissible
/// snapshot's list and the polled filings, the US the 8-Ks complete over the filer's knowable
/// SEC fetch receipts. An offering form reaches it only when the runner supplies it (its SEC
/// events are the 8-Ks: a 3.02 / 3.03 reads as 유증 / 감자).
pub fn adverse_reduce_days(source: &DisclosureSource, market: MarketId, at_ns: i64) -> AdverseDays {
    let tz = market_tz(market);
    let feed = match &source.feed {
        DisclosureFeed::Snapshot { feed, .. } => std::borrow::Cow::Borrowed(feed),
        DisclosureFeed::NoSnapshot(why) => std::borrow::Cow::Owned(Input::Missing(why.clone())),
        DisclosureFeed::SecReceipts(receipts) => std::borrow::Cow::Owned(
            crate::families::disclosure::us_feed(&source.polled, receipts, at_ns),
        ),
    };
    let mut days: Vec<i32> = source
        .polled
        .iter()
        .filter(|filing| filing.available_at_ns <= at_ns)
        .filter(|filing| disclosure::classify(&filing.title).reduces())
        .map(|filing| date32(local_datetime(filing.available_at_ns, tz).date_naive()))
        .collect();
    let since = match feed.as_ref() {
        Input::Present(feed) => {
            days.extend(
                feed.records
                    .iter()
                    .filter(|record: &&Disclosure| disclosure::classify(&record.title).reduces())
                    .map(|record| date32(record.date)),
            );
            Some(date32(feed.complete_from))
        }
        Input::Missing(_) | Input::Unsupported(_) => None,
    };
    days.sort_unstable();
    days.dedup();
    AdverseDays { days, since }
}

/// The decision day of `at_ns` in `market` (the host's `disclosure::decision_day`): its local date
/// and the calendar's open day before it; `None` when the calendar cannot place it.
pub fn decision_day(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    at_ns: i64,
) -> Option<DecisionDay> {
    let date = local_datetime(at_ns, market_tz(market)).date_naive();
    let previous_session = previous_session(calendar, date)?;
    Some(DecisionDay {
        date,
        previous_session,
    })
}

/// Whether the market reads the KR disclosure rule (the US reads the 8-Ks).
const fn applies(market: MarketId) -> bool {
    matches!(market, MarketId::Kr)
}

/// What the instrument filed around the decision day, for the PB-MOM score's catalyst indicator
/// (the host's `disclosure::CatalystReading`): every filing classified by the one title table
/// (`stock_strategy::disclosure::classify` — the A11 gate reads the same), with why a part could
/// not be read (owner 2026-10-13 04:1x: the cause, never a blank "unknown").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalystReading {
    /// The filings read.
    Read {
        /// Filings dated the decision day the poll holds, usable at the instant.
        today: Vec<Hit>,
        /// The instant through which a receipt states the decision day's list read whole (module
        /// doc, "Catalyst coverage"); `None` = no receipt: no filing is not none.
        covered_through: Option<i64>,
        /// Filings dated the previous session in the admissible snapshot's DART list (every
        /// listed KR filer), when the list reaches it.
        previous_session: Vec<Hit>,
        /// The snapshot read, when one was.
        source: Option<String>,
        /// Why a part says less than it seems.
        causes: Vec<String>,
    },
    /// The calendar cannot place the decision day (why).
    Unknown {
        /// Why.
        reason: String,
    },
}

/// What `no_news_window` reads (the host's `disclosure::NewsWindow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewsWindow {
    /// The span cannot be read: a cause code and what it means.
    Unknown {
        /// `US_8K_COVERAGE_UNSTATED` · `CALENDAR_UNKNOWN` · `NO_DISCLOSURE_SNAPSHOT` ·
        /// `DISCLOSURE_LIST_SHORT` · `DISCLOSURE_LIST_MISSING` · `DISCLOSURE_SOURCE_UNSUPPORTED`.
        code: &'static str,
        /// Why, in words.
        detail: String,
    },
    /// The span read: the material filings in it (and any the poll holds today).
    Read {
        /// The pullback's first day (moved to `through` when it is later).
        from: NaiveDate,
        /// The previous closed session — the list's span ends there; today is the poll's.
        through: NaiveDate,
        /// Material filings found: a `disclosure::classify` category matched, its sign not
        /// judged.
        material: usize,
    },
}

/// The 8-K items that make a filing material for `no_news_window` (SB-54) [U]: the agreements,
/// the completed transactions and results, the triggering events, the listing and security
/// changes, the auditor and non-reliance items, control and officers, the articles, Regulation FD
/// and other events. Not material: 5.04 (blackout notice), 5.05 (code of ethics), 5.06 (shell
/// status), 5.07 (the vote), 5.08 (nominations), 6.xx (asset-backed), 9.01 (exhibits). An 8-K
/// naming no item, or an item this list does not know, counts as material: a "no news" claim
/// errs toward news.
pub const MATERIAL_8K_ITEMS: [&str; 21] = [
    "1.01", "1.02", "1.03", "1.04", "1.05", "2.01", "2.02", "2.03", "2.04", "2.05", "2.06", "3.01",
    "3.02", "3.03", "4.01", "4.02", "5.01", "5.02", "5.03", "7.01", "8.01",
];

/// The 8-K items no filing makes material ([`MATERIAL_8K_ITEMS`]).
const ROUTINE_8K_ITEMS: [&str; 6] = ["5.04", "5.05", "5.06", "5.07", "5.08", "9.01"];

/// Whether an SEC filing's form-and-items text (`8-K:2.02,9.01`, `8-K/A:5.02`) is a material 8-K
/// ([`MATERIAL_8K_ITEMS`]); its sign is not judged.
pub fn material_8k(form_items: &str) -> bool {
    let (form, items) = form_items.split_once(':').unwrap_or((form_items, ""));
    if !matches!(form.trim(), "8-K" | "8-K/A") {
        return false;
    }
    let items: Vec<&str> = items
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect();
    items.is_empty()
        || items.iter().any(|item| {
            MATERIAL_8K_ITEMS.contains(item)
                || (!ROUTINE_8K_ITEMS.contains(item) && !item.starts_with("6."))
        })
}

/// The instrument's KR snapshot feed, or why there is none — the host's
/// `book.admissible(..).inputs(instrument).disclosures` and `no_snapshot`.
enum Snapshot<'a> {
    Feed(
        &'a str,
        &'a Input<stock_strategy::accumulate::Feed<Disclosure>>,
    ),
    None(String),
}

fn snapshot_of(source: Option<&DisclosureSource>) -> Snapshot<'_> {
    match source.map(|source| &source.feed) {
        Some(DisclosureFeed::Snapshot { id, feed }) => Snapshot::Feed(id, feed),
        Some(DisclosureFeed::NoSnapshot(why)) => Snapshot::None(why.clone()),
        Some(DisclosureFeed::SecReceipts(_)) => {
            Snapshot::None("the instrument's feed is the SEC receipts".to_owned())
        }
        None => Snapshot::None("no disclosure source supplied".to_owned()),
    }
}

fn polled_of(source: Option<&DisclosureSource>) -> &[PolledFiling] {
    source.map_or(&[], |source| source.polled.as_slice())
}

fn receipts_of(source: Option<&DisclosureSource>) -> &[SecReceipt] {
    match source.map(|source| &source.feed) {
        Some(DisclosureFeed::SecReceipts(receipts)) => receipts.as_slice(),
        _ => &[],
    }
}

/// The [`NewsWindow`] of the instrument from `from` at `at_ns`: the admissible DART list's material
/// filings dated `from ..= the previous closed session`, plus the poll's material filings of the
/// decision day. A material filing the poll holds today is read even when the list is short. In
/// the US the filings are the SEC 8-Ks (SB-54): a material one dated in the window or today is 0;
/// none is `US_8K_COVERAGE_UNSTATED` until the receipts state how far each filer's list was
/// fetched.
pub fn news_window(
    source: Option<&DisclosureSource>,
    day: Option<DecisionDay>,
    market: MarketId,
    from: NaiveDate,
    at_ns: i64,
) -> NewsWindow {
    let Some(day) = day else {
        return NewsWindow::Unknown {
            code: "CALENDAR_UNKNOWN",
            detail: format!("the calendar cannot place the session before {at_ns}"),
        };
    };
    let polled = polled_of(source);
    if !applies(market) {
        return us_news_window(polled, receipts_of(source), &day, from, at_ns);
    }
    let through = day.previous_session;
    let from = from.min(through);
    let material = |title: &str| !disclosure::classify(title).matched_keyword.is_empty();
    let today = polled
        .iter()
        .filter(|filing| {
            filing.date == day.date && filing.available_at_ns <= at_ns && material(&filing.title)
        })
        .count();
    let read = |listed: usize| NewsWindow::Read {
        from,
        through,
        material: listed + today,
    };
    let unknown = |code: &'static str, detail: String| {
        if today > 0 {
            read(0)
        } else {
            NewsWindow::Unknown { code, detail }
        }
    };
    let feed = match snapshot_of(source) {
        Snapshot::Feed(_, feed) => feed,
        Snapshot::None(why) => return unknown("NO_DISCLOSURE_SNAPSHOT", why),
    };
    match feed {
        Input::Present(feed) => {
            if feed.complete_from > from || feed.complete_through < through {
                return unknown(
                    "DISCLOSURE_LIST_SHORT",
                    format!(
                        "the list covers {}..={}, the window {from}..={through}",
                        feed.complete_from, feed.complete_through
                    ),
                );
            }
            read(
                feed.records
                    .iter()
                    .filter(|record: &&Disclosure| {
                        record.date >= from && record.date <= through && material(&record.title)
                    })
                    .count(),
            )
        }
        Input::Missing(why) => unknown("DISCLOSURE_LIST_MISSING", why.to_string()),
        Input::Unsupported(why) => unknown("DISCLOSURE_SOURCE_UNSUPPORTED", why.to_string()),
    }
}

/// The US [`NewsWindow`] (SB-54) over the SEC 8-Ks of the instrument and its filer's fetch
/// receipts: a material 8-K in the window or today is 0; none is 1 only when a receipt committed
/// by the decision was fetched on a US day after the window's last session, asked from the
/// window's first day or earlier, and its list holds the whole window — `filings.recent` not
/// truncated, or its oldest acceptance on a US day before the window's first — else
/// `US_8K_COVERAGE_UNSTATED`.
fn us_news_window(
    sec: &[PolledFiling],
    receipts: &[SecReceipt],
    day: &DecisionDay,
    from: NaiveDate,
    at_ns: i64,
) -> NewsWindow {
    let through = day.previous_session;
    let from = from.min(through);
    let material = sec
        .iter()
        .filter(|filing| filing.available_at_ns <= at_ns && material_8k(&filing.title))
        .filter(|filing| (filing.date >= from && filing.date <= through) || filing.date == day.date)
        .count();
    if material > 0 {
        return NewsWindow::Read {
            from,
            through,
            material,
        };
    }
    let tz = market_tz(MarketId::Us);
    let local = |at: i64| local_datetime(at, tz).date_naive();
    let covered = receipts.iter().any(|receipt| {
        receipt.knowable_ns <= at_ns
            && local(receipt.fetched_at_ns) > through
            && receipt.since <= from
            && (!receipt.truncated
                || receipt
                    .recent_from_ns
                    .is_some_and(|oldest| local(oldest) < from))
    });
    if covered {
        return NewsWindow::Read {
            from,
            through,
            material: 0,
        };
    }
    let last_fetched = receipts
        .iter()
        .filter(|receipt| receipt.knowable_ns <= at_ns)
        .map(|receipt| receipt.fetched_at_ns)
        .max();
    NewsWindow::Unknown {
        code: "US_8K_COVERAGE_UNSTATED",
        detail: format!(
            "no material 8-K in {from}..={through}, and no receipt states the filer's SEC list was \
             read over it (latest receipt fetched at {})",
            last_fetched.map_or_else(|| "none".to_owned(), |at| at.to_string())
        ),
    }
}

/// Stated whenever no filing of the day is held for the instrument and no receipt states the
/// day's list read whole (module doc, "Catalyst coverage").
pub const DAY_UNREAD_CAUSE: &str =
    "당일 공시 목록을 끝까지 읽었다는 영수증이 없음 — 0건이 무공시를 뜻하지 않음";

/// The instant through which `market`'s filing list of `day` is read whole at `at_ns` — the latest
/// knowable receipt of that day (module doc, "Catalyst coverage"); `None` = none. KR reads the
/// DART day-list receipts (market-wide), the US the instrument's SEC fetch receipts.
pub fn day_covered(
    kr_lists: &[ListReceipt],
    sec: &[SecReceipt],
    market: MarketId,
    day: NaiveDate,
    at_ns: i64,
) -> Option<i64> {
    match market {
        MarketId::Kr => kr_lists
            .iter()
            .filter(|receipt| receipt.list_date == day && receipt.knowable_ns <= at_ns)
            .map(|receipt| receipt.fetched_at_ns)
            .max(),
        MarketId::Us => {
            let tz = market_tz(MarketId::Us);
            sec.iter()
                .filter(|receipt| {
                    receipt.knowable_ns <= at_ns
                        && local_datetime(receipt.fetched_at_ns, tz).date_naive() == day
                })
                .map(|receipt| receipt.fetched_at_ns)
                .max()
        }
    }
}

/// The [`CatalystReading`] of the instrument at `at_ns`: the poll's filings dated the decision day
/// — with the instant the receipts state that day's list read whole through — and the admissible
/// snapshot's filings dated the previous session.
pub fn catalyst(
    source: Option<&DisclosureSource>,
    kr_lists: &[ListReceipt],
    day: Option<DecisionDay>,
    market: MarketId,
    at_ns: i64,
) -> CatalystReading {
    let Some(day) = day else {
        return CatalystReading::Unknown {
            reason: format!("the calendar cannot place the session before {at_ns}"),
        };
    };
    let polled = polled_of(source);
    let covered_through = day_covered(kr_lists, receipts_of(source), market, day.date, at_ns);
    let hit = |date: NaiveDate, filing: &str, title: &str| Hit {
        date,
        filing: filing.to_owned(),
        title: title.to_owned(),
        classification: disclosure::classify(title),
    };
    let today: Vec<Hit> = polled
        .iter()
        .filter(|filing| filing.date == day.date && filing.available_at_ns <= at_ns)
        .map(|filing| hit(filing.date, &filing.filing, &filing.title))
        .collect();
    let mut causes = Vec::new();
    if !applies(market) {
        // The US: the 8-Ks dated the decision day; the previous session's are in the same list.
        if today.is_empty() && covered_through.is_none() {
            causes.push(DAY_UNREAD_CAUSE.to_owned());
        }
        let previous_session = polled
            .iter()
            .filter(|filing| filing.date == day.previous_session && filing.available_at_ns <= at_ns)
            .map(|filing| hit(filing.date, &filing.filing, &filing.title))
            .collect();
        return CatalystReading::Read {
            today,
            covered_through,
            previous_session,
            source: Some(SEC_SOURCE.to_owned()),
            causes,
        };
    }
    if today.is_empty() && covered_through.is_none() {
        causes.push(DAY_UNREAD_CAUSE.to_owned());
    }
    let mut previous_session = Vec::new();
    let mut read_from = None;
    match snapshot_of(source) {
        Snapshot::None(why) => causes.push(format!("전 세션 공시 미확인: {why}")),
        Snapshot::Feed(id, feed) => {
            read_from = Some(id.to_owned());
            match feed {
                Input::Present(feed) => {
                    if feed.complete_through < day.previous_session
                        || feed.complete_from > day.previous_session
                    {
                        causes.push(format!(
                            "전 세션 {} 공시 미확인: 목록 범위 {}~{}",
                            day.previous_session, feed.complete_from, feed.complete_through
                        ));
                    } else {
                        previous_session = feed
                            .records
                            .iter()
                            .filter(|record: &&Disclosure| record.date == day.previous_session)
                            .map(|record| hit(record.date, &record.filing, &record.title))
                            .collect();
                    }
                }
                Input::Missing(why) => causes.push(format!("전 세션 공시 미확인: {why}")),
                Input::Unsupported(why) => causes.push(format!("전 세션 공시 원천 없음: {why}")),
            }
        }
    }
    CatalystReading::Read {
        today,
        covered_through,
        previous_session,
        source: read_from,
        causes,
    }
}

/// `catalyst_today` of a [`CatalystReading`] (the host's runner `view_readings`): how many filings
/// of the decision day were seen and whether one has a positive severity, with the day's coverage.
pub fn catalyst_reading(reading: &CatalystReading) -> Reading {
    match reading {
        CatalystReading::Unknown { .. } => catalyst_today(None, None),
        CatalystReading::Read {
            today,
            covered_through,
            ..
        } => catalyst_today(
            Some((
                today.len(),
                today.iter().any(|hit| hit.classification.severity > 0),
            )),
            *covered_through,
        ),
    }
}

/// `no_news_window` of the instrument (the host's runner `no_news_window`): the pullback's start
/// of `d1` (its completed daily bars) as its market-local date, the [`news_window`] from it, and
/// the closed-session span it read.
pub fn no_news_window_reading(
    source: Option<&DisclosureSource>,
    day: Option<DecisionDay>,
    market: MarketId,
    d1: &[stock_data::bar::Bar],
    at_ns: i64,
) -> (Reading, Option<(NaiveDate, NaiveDate)>) {
    let start = match pullback_start_ns(d1) {
        Ok(start) => start,
        Err(missing) => return (Err(missing), None),
    };
    let from = local_datetime(start, market_tz(market)).date_naive();
    match news_window(source, day, market, from, at_ns) {
        NewsWindow::Unknown { code, detail } => (
            Err(Missing {
                code,
                value: 1,
                detail,
            }),
            None,
        ),
        NewsWindow::Read {
            from,
            through,
            material,
        } => (no_news_window(material), Some((from, through))),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AdverseDays, DecisionDay, NaiveDate, NewsWindow, SecReceipt, adverse_reduce_days, date32,
        material_8k, us_news_window,
    };

    /// FLOW-1018 §1-5: F4's adverse filings of a KR source — the snapshot's reduce-category titles
    /// by their date and a polled one by the day it was first seen, the exit's and the neutral
    /// titles left out — complete from the snapshot's first day; without a snapshot the poll's
    /// days stand and no coverage is stated.
    #[test]
    fn the_adverse_days_are_the_reduce_filings_of_the_source() {
        use stock_domain::market::MarketId;
        use stock_domain::quality::Quality;
        use stock_strategy::accumulate::thesis::Disclosure;
        use stock_strategy::accumulate::{Feed, Input};
        use stock_strategy::disclosure::PolledFiling;

        use crate::sources::{DisclosureFeed, DisclosureSource};

        let date = |m: u32, d: u32| NaiveDate::from_ymd_opt(2026, m, d).expect("a date");
        let record = |d: u32, title: &str| Disclosure {
            date: date(10, d),
            title: title.to_owned(),
            filing: format!("R{d}"),
        };
        // 2026-10-16 10:00 Seoul = 01:00 UTC.
        let seen = date(10, 16)
            .and_hms_opt(1, 0, 0)
            .expect("an instant")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("ns");
        let polled = vec![PolledFiling {
            date: date(10, 16),
            filing: "P1".to_owned(),
            title: "주요사항보고서(전환사채권발행결정)".to_owned(),
            available_at_ns: seen,
        }];
        let snapshot = DisclosureSource {
            feed: DisclosureFeed::Snapshot {
                id: "acc-1".to_owned(),
                feed: Input::Present(Feed {
                    complete_from: date(9, 1),
                    complete_through: date(10, 15),
                    records: vec![
                        record(6, "주요사항보고서(유상증자결정)"),
                        record(7, "횡령·배임혐의발생"),
                        record(8, "단일판매ㆍ공급계약체결"),
                    ],
                    quality: Quality::Healthy,
                }),
            },
            polled: polled.clone(),
        };
        assert_eq!(
            adverse_reduce_days(&snapshot, MarketId::Kr, seen),
            AdverseDays {
                days: vec![date32(date(10, 6)), date32(date(10, 16))],
                since: Some(date32(date(9, 1))),
            }
        );
        // Before the poll saw it, the polled filing is not usable.
        assert_eq!(
            adverse_reduce_days(&snapshot, MarketId::Kr, seen - 1).days,
            [date32(date(10, 6))]
        );
        let unsnapshotted = DisclosureSource {
            feed: DisclosureFeed::NoSnapshot("no snapshot".to_owned()),
            polled,
        };
        assert_eq!(
            adverse_reduce_days(&unsnapshotted, MarketId::Kr, seen),
            AdverseDays {
                days: vec![date32(date(10, 16))],
                since: None,
            }
        );
    }

    /// SB-54: an 8-K is material by its items, its sign not judged; exhibits, votes and the like
    /// are not; a bare 8-K or an unknown item errs toward news; other forms are not 8-Ks.
    #[test]
    fn an_8k_is_material_by_its_items() {
        assert!(material_8k("8-K:2.02,9.01"));
        assert!(material_8k("8-K/A:5.02"));
        assert!(material_8k("8-K"));
        assert!(material_8k("8-K:7.99"));
        assert!(!material_8k("8-K:9.01"));
        assert!(!material_8k("8-K:5.07,9.01"));
        assert!(!material_8k("8-K:6.01"));
        assert!(!material_8k("10-Q"));
        assert!(!material_8k("4"));
    }

    /// SB-54: no material 8-K reads 1 only under a receipt committed by the decision, fetched
    /// after the window's last session, whose list reaches before the window's first day.
    #[test]
    fn a_us_window_without_8ks_is_read_only_under_a_covering_receipt() {
        let date = |d: u32| NaiveDate::from_ymd_opt(2026, 10, d).expect("a date");
        // 2026-10-13 09:00 New York (EDT) = 13:00 UTC.
        let ny = |d: u32, h: i64| {
            date(d)
                .and_hms_opt(0, 0, 0)
                .expect("midnight")
                .and_utc()
                .timestamp_nanos_opt()
                .expect("ns")
                + (h + 4) * 3_600_000_000_000
        };
        let day = DecisionDay {
            date: date(13),
            previous_session: date(12),
        };
        let at = ny(13, 9);
        let receipt =
            |fetched: i64, oldest: Option<i64>, truncated: bool, knowable: i64| SecReceipt {
                fetched_at_ns: fetched,
                recent_from_ns: oldest,
                truncated,
                since: date(1) - chrono::Days::new(30),
                knowable_ns: knowable,
            };
        let read = |receipts: &[SecReceipt]| us_news_window(&[], receipts, &day, date(1), at);
        let covered = |window: NewsWindow| matches!(window, NewsWindow::Read { material: 0, .. });
        // fetched this morning, the truncated list reaching September
        assert!(covered(read(&[receipt(
            ny(13, 6),
            Some(ny(20, 0) - 30 * 86_400_000_000_000),
            true,
            ny(13, 6)
        )])));
        // an untruncated list holds every filing
        assert!(covered(read(&[receipt(
            ny(13, 6),
            Some(ny(5, 10)),
            false,
            ny(13, 6)
        )])));
        // truncated, its oldest on the window's first day: unstated
        assert!(!covered(read(&[receipt(
            ny(13, 6),
            Some(ny(1, 10)),
            true,
            ny(13, 6)
        )])));
        // fetched on the window's last session: unstated
        assert!(!covered(read(&[receipt(
            ny(12, 15),
            None,
            false,
            ny(12, 15)
        )])));
        // committed after the decision: unstated
        assert!(!covered(read(&[receipt(
            ny(13, 6),
            None,
            false,
            ny(13, 10)
        )])));
        assert!(!covered(read(&[])));
        // asked from after the window's first day: its older 8-Ks never reached the events
        let late = SecReceipt {
            since: date(2),
            ..receipt(ny(13, 6), None, false, ny(13, 6))
        };
        assert!(!covered(read(&[late])));
    }
}
