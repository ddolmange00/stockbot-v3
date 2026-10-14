//! Goldens: `regular_sessions` — the past sessions' regular totals and the
//! denominators read from them (module doc): a past day's totals are the live
//! accumulation's, the RVOL baseline is the newest twenty known sessions within
//! sixty as knowable at the cutoff, and the X-1 floors over the book are the
//! kernels' over the same numbers.
//!
//! The host's `tests/regular_sessions.rs` goldens moved with the book (the feature-layer
//! design §11 1-b), expectations unchanged; the share ledger is the layer's. The goldens that
//! read a canonical lake and the host's cache file stay the host's; the as-of-the-open one runs
//! here too, over an in-memory source with the lake fixture's days.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_features::regular_sessions::{
    BASELINE_SESSIONS, KnownShareAction, PROFILE_STEPS, ReadDay, RegularDay, RegularSessionBook,
    RegularSessionSource, RvolBaseline, ShareLedger, SourceDay, UnresolvedShareAction,
    regular_days,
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
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let cutoff = kst(session, 9, 0);
    let (book, before) = kr_book(&calendar, session);
    let split = |ex: NaiveDate| ShareLedger {
        known: vec![KnownShareAction {
            ex_date: ex,
            num: 10,
            den: 1,
        }],
        unresolved: Vec::new(),
    };
    let baseline = |actions: &ShareLedger| {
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
    let unresolved = ShareLedger {
        known: Vec::new(),
        unresolved: vec![UnresolvedShareAction {
            date: before[10],
            status: "MISSING: issuer share ratio not stated".into(),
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
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let cutoff = kst(session, 9, 0);
    let (book, before) = kr_book(&calendar, session);
    let whole_day = 400 * 60 * 1_000_000_000;
    let split = ShareLedger {
        known: vec![KnownShareAction {
            ex_date: before[4],
            num: 10,
            den: 1,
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
    let unresolved = ShareLedger {
        known: Vec::new(),
        unresolved: vec![UnresolvedShareAction {
            date: before[10],
            status: "MISSING: issuer share ratio not stated".into(),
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

/// The lake fixture's days in memory (the host's `support/regular_history.rs`): per date, each
/// generation's commit instant and each instrument's one 10:00 minute of `(price, volume)`, its
/// turnover price × volume — generation 1 the first commit, a re-collect the next.
#[derive(Default)]
struct MemoryLake {
    days: BTreeMap<NaiveDate, Vec<Generation>>,
}

/// One instrument's session: `(instrument, price, regular volume)`.
type Day = (String, i64, i64);
/// One generation of a date: its commit instant and its days.
type Generation = (i64, Vec<Day>);

impl MemoryLake {
    fn commit(&mut self, day: NaiveDate, rows: &[Day], committed_at_ns: i64) {
        self.days
            .entry(day)
            .or_default()
            .push((committed_at_ns, rows.to_vec()));
    }

    fn generation(&self, day: NaiveDate, generation: u64) -> Option<&Generation> {
        let index = usize::try_from(generation.checked_sub(1)?).ok()?;
        self.days.get(&day)?.get(index)
    }
}

impl RegularSessionSource for MemoryLake {
    fn current(&mut self, date: NaiveDate) -> Result<Option<u64>, String> {
        Ok(self
            .days
            .get(&date)
            .map(|generations| u64::try_from(generations.len()).expect("generations")))
    }

    fn committed_at(&mut self, date: NaiveDate, generation: u64) -> Result<Option<i64>, String> {
        Ok(self.generation(date, generation).map(|(at, _)| *at))
    }

    fn read(
        &mut self,
        date: NaiveDate,
        _close_ns: i64,
        generation: u64,
    ) -> Result<SourceDay, String> {
        let Some((received_ns, rows)) = self.generation(date, generation) else {
            return Ok(SourceDay::default());
        };
        let minutes = rows
            .iter()
            .map(|(instrument, price, volume)| {
                let price = Fixed::new(*price, 0).expect("price");
                let bar = Bar::with_turnover(
                    kst(date, 10, 0),
                    price,
                    price,
                    price,
                    price,
                    *volume,
                    Some(price.raw() * volume),
                )
                .expect("bar");
                (instrument.clone(), vec![(bar, Quality::Healthy)])
            })
            .collect();
        Ok(SourceDay {
            read: Some(ReadDay {
                received_ns: *received_ns,
                minutes,
            }),
            skipped: None,
            dropped: Vec::new(),
        })
    }
}

/// The host's `a_day_recollected_after_the_open_is_read_at_the_generation_current_at_the_open`
/// over [`MemoryLake`]: twenty-five past KR sessions of [`ONE`] before 2026-10-05, the k-th
/// newest trading `1,000 × (k + 1)` shares, committed at 18:00 KST that day; the newest
/// re-collected at 09:30 of the session. Read during the session, the book holds the generation
/// current at the open; after the close the new one, for the next session.
///
/// ```text
/// the session's baseline   1,000 × (1 + … + 20) / 20                = 10,500
/// the next one's           (999 + 1,000 × (2 + … + 20)) / 20         = 10,499.95
/// ```
#[test]
fn a_day_recollected_after_the_open_is_read_at_the_generation_current_at_the_open() {
    let calendar = kr_calendar();
    let session = date("2026-10-05");
    let before = sessions_before(&calendar, session, 25);
    let mut lake = MemoryLake::default();
    for (k, day) in before.iter().enumerate() {
        let k = i64::try_from(k).expect("index");
        lake.commit(
            *day,
            &[(ONE.to_owned(), 10_000, 1_000 * (k + 1))],
            kst(*day, 18, 0),
        );
    }
    lake.commit(
        before[0],
        &[(ONE.to_owned(), 10_000, 999)],
        kst(session, 9, 30),
    );
    let open = kst(session, 9, 0);
    let mut book = RegularSessionBook::default();
    let (read, changed) = book
        .refresh(&mut lake, MarketId::Kr, &calendar, kst(session, 10, 0))
        .expect("the source reads");
    assert!(changed);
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
    let (read, _) = book
        .refresh(&mut lake, MarketId::Kr, &calendar, evening)
        .expect("the source reads");
    assert_eq!(read.as_of_ns, evening);
    assert_eq!(read.read, vec![(before[0], 2, 1)]);
    let next = date("2026-10-06");
    assert!(matches!(
        book.rvol_baseline(MarketId::Kr, &calendar, ONE, next, kst(next, 9, 0)),
        RvolBaseline::Ready { mean_volume, .. } if mean_volume == 209_999.0 / 20.0
    ));

    // What the host's cache file would hold: every generation read; and a book that takes it
    // back reads nothing more.
    let held = book.sessions(MarketId::Kr);
    assert_eq!(held.len(), 26);
    let mut warm = RegularSessionBook::default();
    warm.absorb(
        MarketId::Kr,
        held.into_iter()
            .map(|(key, session)| (key, session.clone())),
    );
    let (read, changed) = warm
        .refresh(&mut lake, MarketId::Kr, &calendar, evening)
        .expect("the source reads");
    assert!(read.read.is_empty(), "{:?}", read.read);
    assert_eq!(read.cached.len(), 25);
    assert!(!changed);
    assert_eq!(
        warm.rvol_baseline(MarketId::Kr, &calendar, ONE, next, kst(next, 9, 0)),
        book.rvol_baseline(MarketId::Kr, &calendar, ONE, next, kst(next, 9, 0))
    );
}
