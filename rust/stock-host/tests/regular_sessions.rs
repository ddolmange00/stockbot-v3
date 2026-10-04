//! Goldens: `composition::regular_sessions` — the past sessions' regular
//! totals and the denominators read from them (module doc): a past day's
//! totals are the live accumulation's, the RVOL baseline is the newest twenty
//! known sessions within sixty as knowable at the cutoff, and the X-1 floors
//! over the book are the kernels' over the same numbers.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_host::composition::regular_sessions::{
    BASELINE_SESSIONS, RegularDay, RegularSessionBook, RvolBaseline, regular_days,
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

/// The US X-1 floor over the book is the kernel's: the k-th session back
/// trades `43 − k` million dollars in the regular session of a consolidated
/// 64 million — a median share of 67/128, a floor of 5,234,375.
#[test]
fn the_us_x1_floor_reads_the_regular_share_of_each_session() {
    let calendar = UsRuleCalendar::nyse("regular-sessions-fixture").expect("NYSE rules");
    let session = date("2026-10-05");
    let before = sessions_before(&calendar, session, 20);
    let mut book = RegularSessionBook::default();
    for (k, day) in before.iter().enumerate() {
        let dollars = 43 - i64::try_from(k).expect("index");
        book.hold(
            MarketId::Us,
            *day,
            at(*day, 20, 0, -4),
            BTreeMap::from([(
                "NASDAQ:AAPL".to_owned(),
                RegularDay {
                    volume: dollars * 1_000,
                    turnover: Some(dollars * 1_000_000 * 10_000),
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
    assert_eq!(reading.basis, X1Basis::RegularShareOfThreshold);

    // No consolidated official value: every session skipped, not ready.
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
            turnover: Some(20_000_000),
            price_scale: 0,
        }
    );
    assert_eq!(
        days[TWO],
        RegularDay {
            volume: 150,
            turnover: None,
            price_scale: 0,
        }
    );
}
