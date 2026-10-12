//! Goldens: `composition::regular_sessions` — the past sessions' regular
//! totals and the denominators read from them (module doc): a past day's
//! totals are the live accumulation's, the RVOL baseline is the newest twenty
//! known sessions within sixty as knowable at the cutoff, and the X-1 floors
//! over the book are the kernels' over the same numbers.

#[path = "support/regular_history.rs"]
mod regular_history;
#[path = "support/world.rs"]
mod world;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use arrow::ipc::reader::FileReader;
use arrow::ipc::writer::FileWriter;
use arrow::record_batch::RecordBatch;
use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_data::intraday::REGULAR_SESSION_TOTALS_RULE;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_host::composition::regular_sessions::{
    BASELINE_SESSIONS, PROFILE_STEPS, RegularDay, RegularSessionBook, RvolBaseline, regular_days,
};
use stock_strategy::x1_floor::{X1Basis, X1Floor};

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn at(day: NaiveDate, hour: u32, minute: u32, offset_hours: i32) -> i64 {
    FixedOffset::east_opt(offset_hours * 3_600)
        .expect("offset")
        .with_ymd_and_hms(day.year(), day.month(), day.day(), hour, minute, 0)
        .single()
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("nanos")
}

fn kst(day: NaiveDate, hour: u32, minute: u32) -> i64 {
    at(day, hour, minute, 9)
}

/// Every weekday of 2026-06-01 … 2026-12-31, the KR ad hoc closures shut.
fn kr_calendar() -> TradingDaySet {
    let (start, end) = (date("2026-06-01"), date("2026-12-31"));
    let open: BTreeSet<NaiveDate> = start
        .iter_days()
        .take_while(|day| *day <= end)
        .filter(|day| day.weekday().number_from_monday() <= 5)
        .collect();
    TradingDaySet::kr(open, (start, end), "regular-sessions-fixture").expect("calendar")
}

/// The `n` sessions before `day` on `calendar`, newest first.
fn sessions_before(calendar: &dyn MarketCalendar, day: NaiveDate, n: usize) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut cursor = day;
    while out.len() < n {
        cursor = cursor.pred_opt().expect("a day before");
        if calendar.is_open_day(cursor) == Some(true) {
            out.push(cursor);
        }
    }
    out
}

fn traded(volume: i64) -> RegularDay {
    RegularDay {
        volume,
        profile: [volume; PROFILE_STEPS],
        turnover: Some(volume * 10_000),
        price_scale: 0,
    }
}

const ONE: &str = "KRX:000001";
const TWO: &str = "KRX:000002";

/// Thirty past sessions: the k-th newest trades `1,000 × (k + 1)` of [`ONE`]
/// and, every other session, 7 of [`TWO`]; each committed at 16:28 its day.
fn kr_book(calendar: &TradingDaySet, session: NaiveDate) -> (RegularSessionBook, Vec<NaiveDate>) {
    let before = sessions_before(calendar, session, 30);
    let mut book = RegularSessionBook::default();
    for (k, day) in before.iter().enumerate() {
        let k = i64::try_from(k).expect("index");
        let mut days = BTreeMap::from([(ONE.to_owned(), traded(1_000 * (k + 1)))]);
        if k % 2 == 0 {
            days.insert(TWO.to_owned(), traded(7));
        }
        book.hold(MarketId::Kr, *day, kst(*day, 16, 28), days);
    }
    (book, before)
}

/// ```text
/// newest twenty of ONE: 1,000 × (1 + … + 20) / 20 = 10,500
/// the newest day committed after the cutoff: 1,000 × (2 + … + 21) / 20 = 11,500
/// ```
#[test]
fn the_baseline_is_the_newest_twenty_known_sessions_as_of_the_cutoff() {
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let cutoff = kst(session, 9, 0);
    let (mut book, before) = kr_book(&calendar, session);
    assert_eq!(
        book.rvol_baseline(MarketId::Kr, &calendar, ONE, session, cutoff),
        RvolBaseline::Ready {
            mean_volume: 10_500.0,
            sessions: BASELINE_SESSIONS,
            first: before[19],
            last: before[0],
            skipped: 0,
        }
    );

    // A newer generation of the newest day, committed after the open: not
    // knowable at the cutoff, so that day is walked past.
    book.hold(
        MarketId::Kr,
        before[0],
        kst(session, 9, 30),
        BTreeMap::from([(ONE.to_owned(), traded(999))]),
    );
    assert_eq!(
        book.rvol_baseline(MarketId::Kr, &calendar, ONE, session, cutoff),
        RvolBaseline::Ready {
            mean_volume: 11_500.0,
            sessions: BASELINE_SESSIONS,
            first: before[20],
            last: before[1],
            skipped: 1,
        }
    );
    // Asked after it was committed, it is read.
    assert!(matches!(
        book.rvol_baseline(MarketId::Kr, &calendar, ONE, session, kst(session, 10, 0)),
        RvolBaseline::Ready { skipped: 0, .. }
    ));
}

/// Review E-X2: the baseline is on the session's share count. A 1:10 split
/// whose ex-date is the fifth newest session counts the fifteen sessions
/// before it ×10:
///
/// ```text
/// 1,000 × (1 + … + 5) + 10 × 1,000 × (6 + … + 20) = 15,000 + 1,950,000
/// / 20 = 98,250
/// ```
///
/// An action before the window, or one not begun, moves nothing; one in the
/// window without a factor is no baseline, naming it.
#[test]
fn rvol_baseline_rebases_or_refuses_across_a_split_in_its_window() {
    use stock_execution::corporate::ShareAction;
    use stock_host::execution::share_actions::{KnownAction, ShareActions, UnresolvedAction};
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let cutoff = kst(session, 9, 0);
    let (book, before) = kr_book(&calendar, session);
    let split = |ex: NaiveDate| ShareActions {
        known: vec![KnownAction {
            identity: format!("KR-000000001:{ex}:SHARE"),
            revision: 0,
            rows: vec![("kis_ksd:fixture:r0".into(), 0)],
            ex_date: ex.to_string(),
            share: ShareAction {
                boundary_ns: kst(ex, 0, 0),
                factor: stock_position::QtyFactor::new(10, 1).expect("factor"),
            },
            prior: None,
        }],
        unresolved: Vec::new(),
    };
    let baseline = |actions: &ShareActions| {
        book.rvol_baseline_on(MarketId::Kr, &calendar, ONE, session, cutoff, Some(actions))
    };
    assert_eq!(
        baseline(&split(before[4])),
        RvolBaseline::Ready {
            mean_volume: 98_250.0,
            sessions: BASELINE_SESSIONS,
            first: before[19],
            last: before[0],
            skipped: 0,
        }
    );
    // Before the window, or not begun: the stored volumes.
    for ex in [before[25], date("2026-10-06")] {
        assert!(
            matches!(baseline(&split(ex)), RvolBaseline::Ready { mean_volume, .. } if mean_volume == 10_500.0),
            "{ex}"
        );
    }
    assert_eq!(
        book.rvol_baseline_on(MarketId::Kr, &calendar, ONE, session, cutoff, None),
        book.rvol_baseline(MarketId::Kr, &calendar, ONE, session, cutoff)
    );
    // In the window without a factor: no baseline, and why.
    let unresolved = ShareActions {
        known: Vec::new(),
        unresolved: vec![UnresolvedAction {
            identity: "KR-000000001:SHARE".into(),
            date: before[10].to_string(),
            boundary_ns: kst(before[10], 0, 0),
            status: "MISSING: issuer share ratio not stated".into(),
            rows: vec![("kis_ksd:fixture:r0".into(), 0)],
        }],
    };
    match baseline(&unresolved) {
        RvolBaseline::NotReady {
            reason, sessions, ..
        } => {
            assert_eq!(sessions, BASELINE_SESSIONS);
            assert!(reason.contains(&before[10].to_string()), "{reason}");
            assert!(reason.contains("issuer share ratio not stated"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

/// Review E-X2 for the time-of-day baseline: the past sessions' cumulative volumes are on the
/// session's share count — the same 1:10 split on the fifth newest session counts the fifteen
/// before it ×10 (late enough in the session to read each day's whole profile: 1,000 × (1 + … +
/// 5) + 10 × 1,000 × (6 + … + 20) = 1,965,000 summed); in the window without a factor, the cause.
#[test]
fn tod_baseline_rebases_or_refuses_across_a_split_in_its_window() {
    use stock_execution::corporate::ShareAction;
    use stock_host::execution::share_actions::{KnownAction, ShareActions, UnresolvedAction};
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let cutoff = kst(session, 9, 0);
    let (book, before) = kr_book(&calendar, session);
    let whole_day = 400 * 60 * 1_000_000_000;
    let split = ShareActions {
        known: vec![KnownAction {
            identity: format!("KR-000000001:{}:SHARE", before[4]),
            revision: 0,
            rows: vec![("kis_ksd:fixture:r0".into(), 0)],
            ex_date: before[4].to_string(),
            share: ShareAction {
                boundary_ns: kst(before[4], 0, 0),
                factor: stock_position::QtyFactor::new(10, 1).expect("factor"),
            },
            prior: None,
        }],
        unresolved: Vec::new(),
    };
    let past = book
        .tod_baseline_on(
            MarketId::Kr,
            &calendar,
            ONE,
            session,
            cutoff,
            whole_day,
            Some(&split),
        )
        .expect("a baseline");
    assert_eq!(past.iter().sum::<i64>(), 1_965_000);
    let unresolved = ShareActions {
        known: Vec::new(),
        unresolved: vec![UnresolvedAction {
            identity: "KR-000000001:SHARE".into(),
            date: before[10].to_string(),
            boundary_ns: kst(before[10], 0, 0),
            status: "MISSING: issuer share ratio not stated".into(),
            rows: vec![("kis_ksd:fixture:r0".into(), 0)],
        }],
    };
    let (code, _, why) = book
        .tod_baseline_on(
            MarketId::Kr,
            &calendar,
            ONE,
            session,
            cutoff,
            whole_day,
            Some(&unresolved),
        )
        .expect_err("two share counts");
    assert_eq!(code, "RVOL_TOD_SPLIT_UNRESOLVED");
    assert!(why.contains(&before[10].to_string()), "{why}");
}

/// [`TWO`] is in fifteen of the thirty held days: within sixty sessions back
/// that is fifteen known, not twenty — no shorter mean.
#[test]
fn fewer_than_twenty_known_sessions_is_not_ready() {
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let (book, _) = kr_book(&calendar, session);
    assert_eq!(
        book.rvol_baseline(MarketId::Kr, &calendar, TWO, session, kst(session, 9, 0)),
        RvolBaseline::NotReady {
            reason: format!(
                "15 known regular sessions of {TWO} in the 60 before 2026-10-05, fewer than 20 (45 skipped)"
            ),
            sessions: 15,
            skipped: 45,
        }
    );
}

/// The KR X-1 floor over the book is the kernel's over the same
/// cross-sections: `golden_universe.rs`'s legacy-verified generator — the
/// k-th session back from the month anchor trades `(j + 1) × (3,000,000 +
/// (19 − k) × 40,000)` won of instrument `j`, worth 2,000억 or, every third,
/// 500억 — gives the legacy 1,324,072,412 under the regular basis.
#[test]
fn the_kr_x1_floor_reads_the_cross_sections_ending_at_the_month_anchor() {
    let calendar = kr_calendar();
    let latest = date("2026-10-02");
    let anchor = date("2026-10-01");
    let mut sessions = vec![anchor];
    sessions.extend(sessions_before(&calendar, anchor, 19));
    let mut book = RegularSessionBook::default();
    for (k, day) in sessions.iter().enumerate() {
        let i = 19 - i64::try_from(k).expect("index");
        let days = (0..600_i64)
            .map(|j| {
                (
                    format!("KRX:{j:06}"),
                    RegularDay {
                        volume: j + 1,
                        profile: [j + 1; PROFILE_STEPS],
                        turnover: Some((j + 1) * (3_000_000 + i * 40_000)),
                        price_scale: 0,
                    },
                )
            })
            .collect();
        book.hold(MarketId::Kr, *day, kst(*day, 16, 28), days);
    }
    let cap = |instrument: &str, _: NaiveDate| {
        let j: i64 = instrument[4..].parse().expect("number");
        Some(if j % 3 != 0 { 2e11 } else { 5e10 })
    };
    let reading = book.kr_x1_floor(&calendar, latest, kst(latest, 9, 0), cap);
    assert_eq!(reading.anchor, Some(anchor));
    let X1Floor::Ready(floor) = reading.floor else {
        panic!("not ready: {:?}", reading.floor);
    };
    assert_eq!(floor.value, 1_324_072_412.0);
    assert_eq!(floor.basis, X1Basis::RegularQuantileRecalibrated);
    assert_eq!((floor.sample_sessions, floor.skipped_sessions), (20, 0));

    // The anchor's day not knowable yet: nineteen usable, the rest walked.
    let early = book.kr_x1_floor(&calendar, latest, kst(anchor, 16, 0), cap);
    let X1Floor::Ready(floor) = early.floor else {
        panic!("not ready: {:?}", early.floor);
    };
    assert_eq!((floor.sample_sessions, floor.skipped_sessions), (19, 41));
}

/// The US X-1 floor over the book is the kernel's, on volume: the k-th
/// session back trades `43 − k` million shares on the exchanges in the
/// regular session of a consolidated 64 million — a median share of 67/128, a
/// floor of 5,234,375 dollars.
#[test]
fn the_us_x1_floor_reads_the_regular_share_of_each_session() {
    let calendar = UsRuleCalendar::nyse("regular-sessions-fixture").expect("NYSE rules");
    let session = date("2026-10-05");
    let before = sessions_before(&calendar, session, 20);
    let mut book = RegularSessionBook::default();
    for (k, day) in before.iter().enumerate() {
        let millions = 43 - i64::try_from(k).expect("index");
        book.hold(
            MarketId::Us,
            *day,
            at(*day, 20, 0, -4),
            BTreeMap::from([(
                "NASDAQ:AAPL".to_owned(),
                RegularDay {
                    volume: millions * 1_000_000,
                    profile: [millions * 1_000_000; PROFILE_STEPS],
                    // The turnover is not what the share reads.
                    turnover: None,
                    price_scale: 4,
                },
            )]),
        );
    }
    let open = at(session, 9, 30, -4);
    let floor = book.us_x1_floor(&calendar, "NASDAQ:AAPL", session, open, |_| Some(64e6));
    let X1Floor::Ready(reading) = floor else {
        panic!("not ready: {floor:?}");
    };
    assert_eq!(reading.regular_share, Some(0.523_437_5));
    assert_eq!(reading.value, 5_234_375.0);
    assert_eq!(reading.basis, X1Basis::RegularVolumeShareOfThreshold);

    // No consolidated volume: every session skipped, not ready.
    let floor = book.us_x1_floor(&calendar, "NASDAQ:AAPL", session, open, |_| None);
    assert!(matches!(floor, X1Floor::NotReady(_)), "{floor:?}");
}

fn minute(day: NaiveDate, hour: u32, minute: u32, volume: i64, turnover: Option<i64>) -> Bar {
    let price = Fixed::new(10_000, 0).expect("price");
    Bar::with_turnover(
        kst(day, hour, minute),
        price,
        price,
        price,
        price,
        volume,
        turnover,
    )
    .expect("bar")
}

/// A past day's totals are the live accumulation's: the 15:30 closing
/// auction's print is not summed; an admitted minute without a trusted
/// turnover leaves the day's turnover unknown.
#[test]
fn a_past_days_totals_are_the_live_accumulations() {
    let calendar = kr_calendar();
    let day = date("2026-09-22");
    let minutes = BTreeMap::from([
        (
            ONE.to_owned(),
            vec![
                minute(day, 9, 0, 1_200, Some(12_000_000)),
                minute(day, 15, 19, 800, Some(8_000_000)),
                minute(day, 15, 30, 9_000, Some(90_000_000)),
            ],
        ),
        (
            TWO.to_owned(),
            vec![
                minute(day, 9, 0, 100, Some(1_000_000)),
                minute(day, 10, 0, 50, None),
            ],
        ),
    ]);
    let days = regular_days(MarketId::Kr, &calendar, day, &minutes).expect("totals");
    assert_eq!(
        days[ONE],
        RegularDay {
            volume: 2_000,
            // 09:00 in the first 30-minute step, 15:19 in the 13th, the spare
            // step the total.
            profile: [
                1_200, 1_200, 1_200, 1_200, 1_200, 1_200, 1_200, 1_200, 1_200, 1_200, 1_200, 1_200,
                2_000, 2_000,
            ],
            turnover: Some(20_000_000),
            price_scale: 0,
        }
    );
    assert_eq!(
        days[TWO],
        RegularDay {
            volume: 150,
            profile: [
                100, 100, 150, 150, 150, 150, 150, 150, 150, 150, 150, 150, 150, 150,
            ],
            turnover: None,
            price_scale: 0,
        }
    );
}

/// Measurement, not a golden: the book read over a real canonical lake as of
/// now — `STOCK_REGULAR_SESSIONS_LAKE` names it, read only — per market: the
/// sessions read and skipped, the instruments of each day and how many carry a
/// known regular turnover, the time taken. By hand, once:
/// `STOCK_REGULAR_SESSIONS_LAKE=<lake>/canonical cargo test -p stock-host
/// --test regular_sessions -- --ignored --nocapture`.
#[test]
#[ignore = "reads a real canonical lake named by STOCK_REGULAR_SESSIONS_LAKE"]
fn measure_the_book_over_a_real_lake() {
    let root = std::path::PathBuf::from(
        std::env::var("STOCK_REGULAR_SESSIONS_LAKE").expect("STOCK_REGULAR_SESSIONS_LAKE"),
    );
    let unix_ns = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_nanos(),
    )
    .expect("an instant");
    let now = stock_host::service::Time {
        monotonic_ns: 0,
        unix_ns,
    };
    let us = UsRuleCalendar::nyse("measurement").expect("NYSE rules");
    let kr = {
        let (start, end) = (date("2026-01-01"), date("2026-12-31"));
        let open: BTreeSet<NaiveDate> = start
            .iter_days()
            .take_while(|day| *day <= end)
            .filter(|day| day.weekday().number_from_monday() <= 5)
            .collect();
        TradingDaySet::kr(open, (start, end), "measurement").expect("calendar")
    };
    let markets: [(MarketId, &dyn MarketCalendar); 2] = [(MarketId::Kr, &kr), (MarketId::Us, &us)];
    let cache = world::Temp::new();
    for (market, calendar) in markets {
        // A boot without the cache: every day of the window from the lake.
        let mut book = RegularSessionBook::with_cache(Some(cache.0.clone()));
        let started = std::time::Instant::now();
        let report = book
            .refresh(&root, market, calendar, now)
            .expect("the lake reads");
        let elapsed = started.elapsed();
        println!(
            "{market} cold: {} sessions read, {} skipped {:?}, {} instrument-days dropped, cache {:?}, {:.2} s",
            report.read.len(),
            report.skipped.len(),
            report.skipped,
            report.dropped.len(),
            report.cache,
            elapsed.as_secs_f64()
        );
        for (day, instruments, with_turnover) in book.held_days(market) {
            println!("  {day}: {instruments} instruments, {with_turnover} with turnover");
        }
        // The probe after it: nothing moved.
        let again = std::time::Instant::now();
        let report = book
            .refresh(&root, market, calendar, now)
            .expect("the lake reads");
        println!(
            "  probe: {} read, {:.3} s",
            report.read.len(),
            again.elapsed().as_secs_f64()
        );
        // A boot with the cache the cold read wrote.
        let mut warm = RegularSessionBook::with_cache(Some(cache.0.clone()));
        let started = std::time::Instant::now();
        let report = warm
            .refresh(&root, market, calendar, now)
            .expect("the lake reads");
        println!(
            "{market} warm: {} read, {} from the cache, cache {:?}, {:.2} s",
            report.read.len(),
            report.cached.len(),
            report.cache,
            started.elapsed().as_secs_f64()
        );
    }
}

fn time(unix_ns: i64) -> stock_host::service::Time {
    stock_host::service::Time {
        monotonic_ns: 0,
        unix_ns,
    }
}

/// A canonical lake of twenty-five past KR sessions of [`ONE`] before
/// 2026-10-05: the k-th newest trades `1,000 × (k + 1)` shares — generation 1
/// of each day, committed at 18:00 KST that day.
fn kr_lake(calendar: &TradingDaySet) -> (world::Temp, Vec<NaiveDate>) {
    let lake = world::Temp::new();
    let before = sessions_before(calendar, date("2026-10-05"), 25);
    let days: Vec<(NaiveDate, Vec<regular_history::Day>)> = before
        .iter()
        .enumerate()
        .map(|(k, day)| {
            let k = i64::try_from(k).expect("index");
            (*day, vec![(ONE.to_owned(), 10_000, 1_000 * (k + 1))])
        })
        .collect();
    regular_history::commit_sessions(&lake.0, MarketId::Kr, &days);
    (lake, before)
}

fn minute_dir(lake: &std::path::Path, day: NaiveDate) -> std::path::PathBuf {
    stock_lake::layout::partition_dir(
        lake,
        stock_stream::pipeline::BARS_DATASET,
        &format!("market=KR/tf=M1/date={day}"),
    )
    .expect("partition")
}

/// A day re-collected after the session opened (a `--revise` backfill at
/// 09:30) is not that session's: read during the session, the book holds the
/// generation current at the open — every decision of the session, a
/// restart's included, measures against it — and after the close the new one,
/// for the next session.
///
/// ```text
/// the session's baseline   1,000 × (1 + … + 20) / 20                = 10,500
/// the next one's           (999 + 1,000 × (2 + … + 20)) / 20         = 10,499.95
/// ```
#[test]
fn a_day_recollected_after_the_open_is_read_at_the_generation_current_at_the_open() {
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let (lake, before) = kr_lake(&calendar);
    regular_history::commit_session_at(
        &lake.0,
        MarketId::Kr,
        before[0],
        &[(ONE.to_owned(), 10_000, 999)],
        1,
        kst(session, 9, 30),
    );
    let open = kst(session, 9, 0);
    let mut book = RegularSessionBook::default();
    let read = book
        .refresh(&lake.0, MarketId::Kr, &calendar, time(kst(session, 10, 0)))
        .expect("the lake reads");
    assert_eq!(read.as_of_ns, open);
    assert_eq!(book.held(MarketId::Kr, before[0]), Some(1));
    assert_eq!(
        book.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open),
        RvolBaseline::Ready {
            mean_volume: 10_500.0,
            sessions: BASELINE_SESSIONS,
            first: before[19],
            last: before[0],
            skipped: 0,
        }
    );

    // After the close the re-collect is the day's.
    let evening = kst(session, 16, 0);
    let read = book
        .refresh(&lake.0, MarketId::Kr, &calendar, time(evening))
        .expect("the lake reads");
    assert_eq!(read.as_of_ns, evening);
    assert_eq!(read.read, vec![(before[0], 2, 1)]);
    let next = date("2026-10-06");
    assert!(matches!(
        book.rvol_baseline(MarketId::Kr, &calendar, ONE, next, kst(next, 9, 0)),
        RvolBaseline::Ready { mean_volume, .. } if mean_volume == 209_999.0 / 20.0
    ));
}

/// The cache (module doc, "The cache"): a cold read writes it, a warm boot
/// takes every day from it and reads nothing, and both measure the same; a
/// cache that does not read whole is refused, said so, and the days read from
/// the lake again — and written again.
#[test]
fn the_cache_serves_a_boot_and_a_damaged_one_is_read_again() {
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let (lake, _) = kr_lake(&calendar);
    let cache = world::Temp::new();
    let now = time(kst(session, 8, 0));
    let open = kst(session, 9, 0);

    let mut cold = RegularSessionBook::with_cache(Some(cache.0.clone()));
    let read = cold
        .refresh(&lake.0, MarketId::Kr, &calendar, now)
        .expect("the lake reads");
    assert_eq!(read.read.len(), 25);
    assert!(read.cached.is_empty());
    assert_eq!(read.cache, ["none", "written 25 sessions"]);

    let mut warm = RegularSessionBook::with_cache(Some(cache.0.clone()));
    let read = warm
        .refresh(&lake.0, MarketId::Kr, &calendar, now)
        .expect("the lake reads");
    assert!(read.read.is_empty(), "{read:?}");
    assert_eq!(read.cached.len(), 25);
    assert_eq!(read.cache, ["loaded 25 sessions"]);
    assert_eq!(
        warm.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open),
        cold.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open)
    );

    let file = cache.0.join("regular_sessions_KR.arrow");
    let bytes = std::fs::read(&file).expect("the cache");
    std::fs::write(&file, &bytes[..bytes.len() / 2]).expect("damaged");
    let mut again = RegularSessionBook::with_cache(Some(cache.0.clone()));
    let read = again
        .refresh(&lake.0, MarketId::Kr, &calendar, now)
        .expect("the lake reads");
    assert_eq!(read.read.len(), 25);
    assert!(
        read.cache[0].starts_with("REGULAR_CACHE_REFUSED"),
        "{:?}",
        read.cache
    );
    assert_eq!(read.cache[1], "written 25 sessions");
    assert_eq!(
        again.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open),
        cold.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open)
    );
}

/// The rule a cache file says its days were summed under.
fn rule_of(file: &std::path::Path) -> Option<String> {
    let reader = FileReader::try_new(std::fs::File::open(file).expect("the cache"), None)
        .expect("an Arrow file");
    reader.schema().metadata().get("rule").cloned()
}

/// A cache summed under another rule (`stock_data::intraday::
/// REGULAR_SESSION_TOTALS_RULE`, bumped with any change to the aggregation) is
/// refused though its rows are whole and hash to its digest: said so, the
/// days read from the lake again and written under the current rule.
#[test]
fn a_cache_summed_under_another_rule_is_refused_and_read_again() {
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let (lake, _) = kr_lake(&calendar);
    let cache = world::Temp::new();
    let now = time(kst(session, 8, 0));
    let open = kst(session, 9, 0);
    let mut cold = RegularSessionBook::with_cache(Some(cache.0.clone()));
    cold.refresh(&lake.0, MarketId::Kr, &calendar, now)
        .expect("the lake reads");
    let file = cache.0.join("regular_sessions_KR.arrow");
    assert_eq!(rule_of(&file).as_deref(), Some(REGULAR_SESSION_TOTALS_RULE));

    // The same rows and digest, the schema naming another rule.
    let other = "regular_sessions.v0";
    assert_ne!(other, REGULAR_SESSION_TOTALS_RULE);
    let reader = FileReader::try_new(std::fs::File::open(&file).expect("the cache"), None)
        .expect("an Arrow file");
    let mut metadata = reader.schema().metadata().clone();
    metadata.insert("rule".to_owned(), other.to_owned());
    let schema = Arc::new(reader.schema().as_ref().clone().with_metadata(metadata));
    let batches: Vec<RecordBatch> = reader
        .map(|batch| {
            let batch = batch.expect("a batch");
            RecordBatch::try_new(schema.clone(), batch.columns().to_vec()).expect("the columns")
        })
        .collect();
    let mut writer = FileWriter::try_new(std::fs::File::create(&file).expect("rewritten"), &schema)
        .expect("a writer");
    for batch in &batches {
        writer.write(batch).expect("written");
    }
    writer.finish().expect("finished");
    drop(writer);
    assert_eq!(rule_of(&file).as_deref(), Some(other));

    let mut again = RegularSessionBook::with_cache(Some(cache.0.clone()));
    let read = again
        .refresh(&lake.0, MarketId::Kr, &calendar, now)
        .expect("the lake reads");
    assert!(
        read.cache[0].starts_with("REGULAR_CACHE_REFUSED") && read.cache[0].contains(other),
        "{:?}",
        read.cache
    );
    assert_eq!(read.read.len(), 25);
    assert!(read.cached.is_empty(), "{read:?}");
    assert_eq!(read.cache[1], "written 25 sessions");
    assert_eq!(rule_of(&file).as_deref(), Some(REGULAR_SESSION_TOTALS_RULE));
    assert_eq!(
        again.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open),
        cold.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open)
    );
}

/// The generation current at the open survives the lake's collecting it:
/// re-collected twice after the open (generations 2 and 3) and generation 2
/// collected, a restart during the session finds generation 1 in the cache.
#[test]
fn a_generation_the_lake_collected_is_served_from_the_cache() {
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let (lake, before) = kr_lake(&calendar);
    let cache = world::Temp::new();
    let mut booted = RegularSessionBook::with_cache(Some(cache.0.clone()));
    booted
        .refresh(&lake.0, MarketId::Kr, &calendar, time(kst(session, 8, 0)))
        .expect("the lake reads");
    for (revision, at) in [(1, kst(session, 9, 20)), (2, kst(session, 9, 40))] {
        regular_history::commit_session_at(
            &lake.0,
            MarketId::Kr,
            before[0],
            &[(ONE.to_owned(), 10_000, 777)],
            revision,
            at,
        );
    }
    std::fs::remove_file(stock_lake::layout::manifest_path(
        &minute_dir(&lake.0, before[0]),
        2,
    ))
    .expect("generation 2 collected");

    let mut restarted = RegularSessionBook::with_cache(Some(cache.0.clone()));
    let read = restarted
        .refresh(&lake.0, MarketId::Kr, &calendar, time(kst(session, 10, 0)))
        .expect("the lake reads");
    assert_eq!(restarted.held(MarketId::Kr, before[0]), Some(1));
    assert!(read.cached.contains(&(before[0], 1)), "{read:?}");
    let open = kst(session, 9, 0);
    assert_eq!(
        restarted.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open),
        booted.rvol_baseline(MarketId::Kr, &calendar, ONE, session, open)
    );
}
