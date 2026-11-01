//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): KR/US calendar and session parity.
//!
//! Three layers of evidence, per `IMP-20-KERNEL.md` §11:
//!
//! 1. **Published calendars.** The NYSE holiday and early-close sets for
//!    2025-2028 are the dates nyse.com publishes; the tests spell them out
//!    rather than re-deriving them, so a change in the computus or the Rule 7.2
//!    observance shows up as a diff against the exchange, not against itself.
//! 2. **Python parity.** Every instant fixture below was measured by running
//!    the Python original in the repository venv — `zoneinfo` resolved the DST
//!    offsets and `session_phase` / `us_phase` produced the phase. The exact
//!    commands and outputs are recorded in the S8 B worker report; each fixture
//!    carries its UTC instant and its exchange-local rendering in a comment.
//! 3. **Boundary and malformed cases.** Half-open window edges to the minute,
//!    an unknown date, an inverted range and an out-of-table day.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use stock_data::calendar::session::{
    KR_LUNCH_SUPPRESS_END, KR_LUNCH_SUPPRESS_START, KR_MANAGE_SESSION_END, KR_MORNING_PRIME_END,
    KR_MORNING_PRIME_START, KR_NXT_AFTER_OPEN, is_in_local_window,
};
use stock_data::calendar::{
    KrSessionPhase, LocalMinute, MarketCalendar, SessionState, TradingDaySet, TradingDayVerdict,
    UsRuleCalendar, UsSessionPhase, add_trading_days, easter_sunday, trading_days_between,
    us_early_close_days, us_market_holidays,
};
use stock_data::calendar::{kr_session_phase, market_tz, us_session_phase};
use stock_data::error::KernelError;
use stock_domain::market::MarketId;

// ── fixture helpers ─────────────────────────────────────────────────────────

fn day(year: i32, month: u32, date: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, date).expect("fixture date is civil")
}

fn days(spec: &[(i32, u32, u32)]) -> BTreeSet<NaiveDate> {
    spec.iter().map(|(y, m, d)| day(*y, *m, *d)).collect()
}

/// UTC instant → nanoseconds since the Unix epoch.
fn utc_ns(year: i32, month: u32, date: u32, hour: u32, minute: u32) -> i64 {
    day(year, month, date)
        .and_hms_opt(hour, minute, 0)
        .expect("fixture time is civil")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("fixture instant is representable")
}

/// KST wall clock → UTC nanoseconds. KST has no DST: the offset is +09:00 all
/// year, which is why this helper may subtract a constant and the ET fixtures
/// may not.
fn kst_ns(year: i32, month: u32, date: u32, hour: u32, minute: u32) -> i64 {
    utc_ns(year, month, date, hour, minute) - 9 * 3_600 * 1_000_000_000
}

fn nyse() -> UsRuleCalendar {
    UsRuleCalendar::nyse("nyse-rule7.2+adhoc@2026-09-20").expect("published closures are civil")
}

#[test]
fn dated_late_session_controls_phase_and_finality_without_changing_other_days() {
    use stock_data::calendar::SessionHours;
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    // Injected late-open/late-close fixture, not a claim about this civil date.
    hours.open_auction = LocalMinute::new(9, 50).unwrap();
    hours.regular_open = LocalMinute::new(10, 0).unwrap();
    hours.close_auction = LocalMinute::new(16, 20).unwrap();
    hours.session_complete = LocalMinute::new(16, 30).unwrap();
    hours.after_hours = LocalMinute::new(16, 40).unwrap();
    let date = day(2026, 9, 22);
    let cal = kr_september_2026()
        .with_session_hours(std::collections::BTreeMap::from([(date, hours)]))
        .unwrap();
    assert_eq!(
        cal.session_state(kst_ns(2026, 9, 22, 9, 59)).unwrap(),
        SessionState::OpenAuction
    );
    assert_eq!(
        cal.session_state(kst_ns(2026, 9, 22, 10, 0)).unwrap(),
        SessionState::Regular
    );
    assert_eq!(
        cal.session_state(kst_ns(2026, 9, 22, 15, 45)).unwrap(),
        SessionState::Regular
    );
    assert_eq!(
        cal.latest_completed_session(kst_ns(2026, 9, 22, 16, 29))
            .unwrap(),
        Some(day(2026, 9, 21))
    );
    assert_eq!(
        cal.latest_completed_session(kst_ns(2026, 9, 22, 16, 30))
            .unwrap(),
        Some(date)
    );
    assert_eq!(
        cal.session_hours(day(2026, 9, 23)).unwrap(),
        SessionHours::standard(MarketId::Kr, false)
    );
}

#[test]
fn dated_hours_refuse_closed_unknown_and_incoherent_dates() {
    use stock_data::calendar::SessionHours;
    let standard = SessionHours::standard(MarketId::Kr, false);
    for date in [day(2026, 9, 24), day(2027, 1, 2)] {
        assert!(
            kr_september_2026()
                .with_session_hours(std::collections::BTreeMap::from([(date, standard)]),)
                .is_err()
        );
    }
    let mut invalid = standard;
    invalid.regular_open = LocalMinute::new(16, 0).unwrap();
    assert!(
        kr_september_2026()
            .with_session_hours(std::collections::BTreeMap::from([(
                day(2026, 9, 22),
                invalid
            )]),)
            .is_err()
    );
    let mut invalid = standard;
    invalid.session_complete = LocalMinute::new(15, 19).unwrap();
    assert!(invalid.validate().is_err());
}

/// KR session table measured from the Python XKRX calendar on 2026-09-20:
/// `kr_is_open_day` for every date in 2026-09-14..2026-09-30 answered
/// `True` for the weekdays below and `False` for 09-19/20 (weekend),
/// 09-24/25 (Chuseok) and 09-26/27 (weekend).
fn kr_september_2026() -> TradingDaySet {
    TradingDaySet::kr(
        days(&[
            (2026, 9, 14),
            (2026, 9, 15),
            (2026, 9, 16),
            (2026, 9, 17),
            (2026, 9, 18),
            (2026, 9, 21),
            (2026, 9, 22),
            (2026, 9, 23),
            (2026, 9, 28),
            (2026, 9, 29),
            (2026, 9, 30),
        ]),
        (day(2026, 9, 14), day(2026, 9, 30)),
        "xkrx@2026-09-20",
    )
    .expect("fixture table is well formed")
}

// ── 1. NYSE rules against the published calendar ────────────────────────────

#[test]
fn easter_and_good_friday_match_the_computus() {
    assert_eq!(easter_sunday(2026).unwrap(), day(2026, 4, 5));
    assert_eq!(easter_sunday(2027).unwrap(), day(2027, 3, 28));
    assert_eq!(easter_sunday(2028).unwrap(), day(2028, 4, 16));
    // Good Friday is Easter minus two days and is in the holiday set.
    assert!(us_market_holidays(2026).unwrap().contains(&day(2026, 4, 3)));
}

#[test]
fn holiday_sets_match_the_published_years() {
    assert_eq!(
        us_market_holidays(2026).unwrap(),
        days(&[
            (2026, 1, 1),   // New Year's (Thu)
            (2026, 1, 19),  // MLK
            (2026, 2, 16),  // Washington's Birthday
            (2026, 4, 3),   // Good Friday
            (2026, 5, 25),  // Memorial Day
            (2026, 6, 19),  // Juneteenth
            (2026, 7, 3),   // Independence Day observed (7/4 = Sat)
            (2026, 9, 7),   // Labor Day
            (2026, 11, 26), // Thanksgiving
            (2026, 12, 25), // Christmas
        ])
    );
    assert_eq!(
        us_market_holidays(2027).unwrap(),
        days(&[
            (2027, 1, 1),   // New Year's (Fri)
            (2027, 1, 18),  // MLK
            (2027, 2, 15),  // Washington's Birthday
            (2027, 3, 26),  // Good Friday
            (2027, 5, 31),  // Memorial Day
            (2027, 6, 18),  // Juneteenth observed (6/19 = Sat)
            (2027, 7, 5),   // Independence Day observed (7/4 = Sun)
            (2027, 9, 6),   // Labor Day
            (2027, 11, 25), // Thanksgiving
            (2027, 12, 24), // Christmas observed (12/25 = Sat)
        ])
    );
}

/// DESK-1101 P3-4: the rule calendar keeps each year's holidays and early closes once per
/// process (1900..=2200) and computes any other year as before — every verdict, inside the
/// table, across its edges and outside it, is the one the rules give for the day.
#[test]
fn tabled_years_answer_what_the_rules_compute() {
    let nyse = nyse();
    let mut date = day(1898, 12, 1);
    while date <= day(2202, 1, 31) {
        let year = chrono::Datelike::year(&date);
        let weekday = chrono::Datelike::weekday(&date).num_days_from_monday();
        let ad_hoc = [day(2018, 12, 5), day(2025, 1, 9)].contains(&date);
        let trading = weekday < 5
            && !ad_hoc
            && !us_market_holidays(year)
                .expect("a holiday year")
                .contains(&date);
        let early = trading
            && us_early_close_days(year)
                .expect("an early close year")
                .contains(&date);
        assert_eq!(nyse.is_trading_day(date), Ok(trading), "{date}");
        assert_eq!(nyse.is_early_close_day(date), Ok(early), "{date}");
        date = date.succ_opt().expect("next day");
    }
}

#[test]
fn new_years_on_a_saturday_is_not_observed_at_all() {
    // 2028-01-01 = Saturday → the Rule 7.2 accounting-period carve-out: nine
    // holidays, and 2027-12-31 stays a full trading day.
    let holidays = us_market_holidays(2028).unwrap();
    assert_eq!(
        holidays,
        days(&[
            (2028, 1, 17),
            (2028, 2, 21),
            (2028, 4, 14),
            (2028, 5, 29),
            (2028, 6, 19),
            (2028, 7, 4),
            (2028, 9, 4),
            (2028, 11, 23),
            (2028, 12, 25),
        ])
    );
    assert!(!holidays.contains(&day(2028, 1, 1)));
    assert!(
        !us_market_holidays(2027)
            .unwrap()
            .contains(&day(2027, 12, 31))
    );
    assert!(nyse().is_trading_day(day(2027, 12, 31)).unwrap());
}

#[test]
fn christmas_on_a_saturday_closes_the_preceding_friday() {
    // 2021-12-25 = Saturday → 12-24 is the observed holiday, not an early close.
    assert!(
        us_market_holidays(2021)
            .unwrap()
            .contains(&day(2021, 12, 24))
    );
    assert!(!nyse().is_trading_day(day(2021, 12, 24)).unwrap());
    assert!(!nyse().is_early_close_day(day(2021, 12, 24)).unwrap());
}

#[test]
fn juneteenth_starts_in_2022() {
    let before = us_market_holidays(2021).unwrap();
    assert!(!before.contains(&day(2021, 6, 18))); // 6/19/2021 = Sat, not observed
    assert!(!before.contains(&day(2021, 6, 19)));
    // 6/19/2022 = Sun → observed Monday.
    assert!(
        us_market_holidays(2022)
            .unwrap()
            .contains(&day(2022, 6, 20))
    );
}

#[test]
fn early_close_sets_match_the_published_years() {
    assert_eq!(
        us_early_close_days(2025).unwrap(),
        days(&[(2025, 7, 3), (2025, 11, 28), (2025, 12, 24)])
    );
    assert_eq!(
        us_early_close_days(2026).unwrap(),
        days(&[(2026, 11, 27), (2026, 12, 24)])
    );
    // 2027-12-24 is the observed Christmas holiday, so it is a full closure.
    assert_eq!(us_early_close_days(2027).unwrap(), days(&[(2027, 11, 26)]));
    assert_eq!(
        us_early_close_days(2028).unwrap(),
        days(&[(2028, 7, 3), (2028, 11, 24)])
    );
}

#[test]
fn july_3_is_a_closure_or_a_short_day_but_never_both() {
    let cal = nyse();
    // 2026: 7/4 = Sat → 7/3 is the OBSERVED FULL HOLIDAY.
    assert!(us_market_holidays(2026).unwrap().contains(&day(2026, 7, 3)));
    assert!(
        !us_early_close_days(2026)
            .unwrap()
            .contains(&day(2026, 7, 3))
    );
    assert!(!cal.is_trading_day(day(2026, 7, 3)).unwrap());
    assert!(!cal.is_early_close_day(day(2026, 7, 3)).unwrap());
    // 2027: 7/4 = Sun → 7/5 Mon is the holiday and 7/2 Fri stays a full session.
    assert!(cal.is_trading_day(day(2027, 7, 2)).unwrap());
    assert!(!cal.is_early_close_day(day(2027, 7, 2)).unwrap());
    assert!(!cal.is_trading_day(day(2027, 7, 5)).unwrap());
    // 2028: 7/3 = Mon → a 13:00 ET short session, and an open day.
    assert!(cal.is_trading_day(day(2028, 7, 3)).unwrap());
    assert!(cal.is_early_close_day(day(2028, 7, 3)).unwrap());
}

#[test]
fn ad_hoc_closures_beat_the_rules_and_an_early_close_is_still_open() {
    let cal = nyse();
    assert!(!cal.is_trading_day(day(2025, 1, 9)).unwrap()); // Carter mourning day
    assert!(!cal.is_trading_day(day(2018, 12, 5)).unwrap()); // Bush mourning day
    assert_eq!(cal.is_open_day(day(2026, 7, 6)), Some(true)); // Mon after the 4th
    assert_eq!(cal.is_open_day(day(2026, 7, 4)), Some(false)); // Saturday
    assert_eq!(cal.is_open_day(day(2026, 11, 27)), Some(true)); // short, still open
    // The ad-hoc set is injectable; an empty one restores the pure rule verdict.
    let rules_only = UsRuleCalendar::new(BTreeSet::new(), "rules-only");
    assert!(rules_only.is_trading_day(day(2025, 1, 9)).unwrap());
}

#[test]
fn trading_days_in_enumerates_inclusively_and_skips_the_closure() {
    let cal = nyse();
    // 2026-07-01 Wed .. 07-07 Tue: 07-03 observed holiday, 07-04/05 weekend.
    assert_eq!(
        cal.trading_days_in(day(2026, 7, 1), day(2026, 7, 7))
            .unwrap(),
        vec![
            day(2026, 7, 1),
            day(2026, 7, 2),
            day(2026, 7, 6),
            day(2026, 7, 7)
        ]
    );
    // end < start is an empty enumeration, not an error (Python `while` loop).
    assert!(
        cal.trading_days_in(day(2026, 7, 7), day(2026, 7, 1))
            .unwrap()
            .is_empty()
    );
}

// ── 2. KR session boundaries ────────────────────────────────────────────────

#[test]
fn kr_phase_boundaries_are_half_open_to_the_minute() {
    // 2026-09-18 (Fri) is an open day in the measured XKRX table. Every pin
    // below is the Python `session_phase(..., is_trading_day=True)` output.
    let pins: &[(u32, u32, KrSessionPhase)] = &[
        (7, 59, KrSessionPhase::Closed),
        (8, 0, KrSessionPhase::NxtPre),
        (8, 49, KrSessionPhase::NxtPre),
        (8, 50, KrSessionPhase::PreOpen),
        (8, 59, KrSessionPhase::PreOpen),
        (9, 0, KrSessionPhase::Continuous),
        (15, 19, KrSessionPhase::Continuous),
        (15, 20, KrSessionPhase::Closing),
        (15, 29, KrSessionPhase::Closing),
        (15, 30, KrSessionPhase::Closing), // 15:30 finalizes the bar, not the phase
        (15, 39, KrSessionPhase::Closing),
        (15, 40, KrSessionPhase::NxtAfter),
        (19, 59, KrSessionPhase::NxtAfter),
        (20, 0, KrSessionPhase::Closed),
    ];
    for (hour, minute, expected) in pins {
        let local = LocalMinute::new(*hour as u8, *minute as u8).unwrap();
        assert_eq!(
            kr_session_phase(local, true),
            *expected,
            "{hour:02}:{minute:02} KST"
        );
    }
}

#[test]
fn kr_ns_fixture_agrees_with_the_python_timestamp() {
    // Python: datetime.fromisoformat("2026-09-18T08:59:00+09:00").timestamp()*1e9
    assert_eq!(kst_ns(2026, 9, 18, 8, 59), 1_789_689_540_000_000_000);
    let cal = kr_september_2026();
    assert_eq!(
        cal.session_state(1_789_689_540_000_000_000).unwrap(),
        SessionState::OpenAuction // 08:50-09:00 call auction
    );
}

#[test]
fn kr_session_state_maps_every_phase() {
    let cal = kr_september_2026();
    let pins: &[(u32, u32, SessionState)] = &[
        (8, 30, SessionState::PreOpen),       // NXT pre
        (8, 55, SessionState::OpenAuction),   // KRX call auction
        (10, 0, SessionState::Regular),       // continuous
        (15, 25, SessionState::CloseAuction), // closing auction
        (16, 0, SessionState::AfterHours),    // NXT after
        (21, 0, SessionState::Closed),        // after 20:00
    ];
    for (hour, minute, expected) in pins {
        assert_eq!(
            cal.session_state(kst_ns(2026, 9, 18, *hour, *minute))
                .unwrap(),
            *expected,
            "{hour:02}:{minute:02} KST"
        );
    }
    // A calendar never reports a halt: it is an exchange event, not a time of
    // day. Every minute of an open day and of a closed day is checked.
    assert!(SessionState::ALL.contains(&SessionState::Halted));
    for minute in 0..LocalMinute::MINUTES_PER_DAY {
        let (hour, minute) = (u32::from(minute / 60), u32::from(minute % 60));
        for date in [18u32, 24] {
            assert_ne!(
                cal.session_state(kst_ns(2026, 9, date, hour, minute))
                    .unwrap(),
                SessionState::Halted
            );
        }
    }
}

#[test]
fn kr_closed_day_is_closed_and_an_uncovered_day_is_unknown() {
    let cal = kr_september_2026();
    // 2026-09-24 Chuseok: inside the table, measured closed → Closed, no day.
    assert_eq!(
        cal.session_state(kst_ns(2026, 9, 24, 10, 0)).unwrap(),
        SessionState::Closed
    );
    assert_eq!(cal.trading_day(kst_ns(2026, 9, 24, 10, 0)).unwrap(), None);
    // 2026-10-05: outside the table's range → UNKNOWN, never "closed".
    assert_eq!(cal.is_open_day(day(2026, 10, 5)), None);
    assert!(matches!(
        cal.session_state(kst_ns(2026, 10, 5, 10, 0)),
        Err(KernelError::CalendarUnknown(_))
    ));
    assert!(matches!(
        cal.trading_day(kst_ns(2026, 10, 5, 10, 0)),
        Err(KernelError::CalendarUnknown(_))
    ));
}

#[test]
fn kr_trading_day_carries_market_and_no_early_close() {
    let cal = kr_september_2026();
    let td = cal
        .trading_day(kst_ns(2026, 9, 18, 10, 0))
        .unwrap()
        .unwrap();
    assert_eq!(td.market, MarketId::Kr);
    assert_eq!(td.date, day(2026, 9, 18));
    assert!(!td.early_close);
    assert_eq!(cal.market(), MarketId::Kr);
    assert_eq!(cal.revision().as_str(), "xkrx@2026-09-20");
}

#[test]
fn kr_latest_completed_session_flips_at_the_closing_auction() {
    let cal = kr_september_2026();
    // Python `latest_completed_session` with [09-16, 09-17, 09-18]:
    //   15:29 KST → 2026-09-17, 15:30 KST → 2026-09-18.
    assert_eq!(
        cal.latest_completed_session(kst_ns(2026, 9, 18, 15, 29))
            .unwrap(),
        Some(day(2026, 9, 17))
    );
    assert_eq!(
        cal.latest_completed_session(kst_ns(2026, 9, 18, 15, 30))
            .unwrap(),
        Some(day(2026, 9, 18))
    );
    // Over the Chuseok break the answer holds at the last finished session.
    assert_eq!(
        cal.latest_completed_session(kst_ns(2026, 9, 25, 10, 0))
            .unwrap(),
        Some(day(2026, 9, 23))
    );
    // Before the first day in the table there is nothing completed.
    assert_eq!(
        cal.latest_completed_session(kst_ns(2026, 9, 14, 9, 0))
            .unwrap(),
        None
    );
}

#[test]
fn kr_intraday_windows_are_half_open_and_an_empty_window_is_false() {
    let morning = |h, m| {
        is_in_local_window(
            LocalMinute::new(h, m).unwrap(),
            KR_MORNING_PRIME_START,
            KR_MORNING_PRIME_END,
        )
    };
    assert!(morning(9, 0));
    assert!(morning(9, 29));
    assert!(!morning(8, 59));
    assert!(!morning(9, 30));

    let lunch = |h, m| {
        is_in_local_window(
            LocalMinute::new(h, m).unwrap(),
            KR_LUNCH_SUPPRESS_START,
            KR_LUNCH_SUPPRESS_END,
        )
    };
    assert!(lunch(11, 30));
    assert!(lunch(12, 59));
    assert!(!lunch(11, 29));
    assert!(!lunch(13, 0));

    // start >= end is an empty window, not an inverted one.
    assert!(!is_in_local_window(
        LocalMinute::new(12, 0).unwrap(),
        KR_LUNCH_SUPPRESS_END,
        KR_LUNCH_SUPPRESS_START
    ));
}

#[test]
fn manage_session_end_is_its_own_constant() {
    // Equal to the NXT after-market open by coincidence, not by meaning: the
    // Python SSOT forbids reusing one for the other when after-hours trading
    // arrives. Equal value, separate constants.
    assert_eq!(KR_MANAGE_SESSION_END, KR_NXT_AFTER_OPEN);
    assert_eq!(KR_MANAGE_SESSION_END.hour(), 15);
    assert_eq!(KR_MANAGE_SESSION_END.minute(), 40);
}

// ── 3. US sessions, DST and early close ─────────────────────────────────────

#[test]
fn us_dst_shifts_the_phase_for_the_same_utc_wall_time() {
    let cal = nyse();
    // DST begins 2026-03-08. Same 14:00 UTC, different ET phase.
    // Python: 2026-03-06T14:00Z → 09:00-05:00 → "pre"
    assert_eq!(utc_ns(2026, 3, 6, 14, 0), 1_772_805_600_000_000_000);
    assert_eq!(
        cal.session_state(utc_ns(2026, 3, 6, 14, 0)).unwrap(),
        SessionState::PreOpen
    );
    // Python: 2026-03-09T14:00Z → 10:00-04:00 → "regular"
    assert_eq!(utc_ns(2026, 3, 9, 14, 0), 1_773_064_800_000_000_000);
    assert_eq!(
        cal.session_state(utc_ns(2026, 3, 9, 14, 0)).unwrap(),
        SessionState::Regular
    );
    // DST ends 2026-11-01. Same 20:00 UTC, different ET phase.
    // Python: 2026-10-30T20:00Z → 16:00-04:00 → "after"
    assert_eq!(
        cal.session_state(utc_ns(2026, 10, 30, 20, 0)).unwrap(),
        SessionState::AfterHours
    );
    // Python: 2026-11-02T20:00Z → 15:00-05:00 → "regular"
    assert_eq!(
        cal.session_state(utc_ns(2026, 11, 2, 20, 0)).unwrap(),
        SessionState::Regular
    );
}

#[test]
fn us_early_close_moves_only_the_regular_close() {
    let cal = nyse();
    // 2026-11-27 (Black Friday) closes 13:00 ET.
    // Python: 17:59Z → 12:59-05:00 → "regular"; 18:00Z → 13:00-05:00 → "after".
    assert_eq!(
        cal.session_state(utc_ns(2026, 11, 27, 17, 59)).unwrap(),
        SessionState::Regular
    );
    assert_eq!(
        cal.session_state(utc_ns(2026, 11, 27, 18, 0)).unwrap(),
        SessionState::AfterHours
    );
    // A full session on the same ET wall clock stays regular until 16:00.
    // 2026-11-30 (Mon) 13:00 ET = 18:00Z.
    assert_eq!(
        cal.session_state(utc_ns(2026, 11, 30, 18, 0)).unwrap(),
        SessionState::Regular
    );
    // Pre-market and after-market boundaries do not move with the early close.
    assert_eq!(
        us_session_phase(LocalMinute::new(4, 0).unwrap(), true, true),
        UsSessionPhase::Pre
    );
    assert_eq!(
        us_session_phase(LocalMinute::new(3, 59).unwrap(), true, true),
        UsSessionPhase::Closed
    );
    assert_eq!(
        us_session_phase(LocalMinute::new(19, 59).unwrap(), true, true),
        UsSessionPhase::After
    );
    assert_eq!(
        us_session_phase(LocalMinute::new(20, 0).unwrap(), true, true),
        UsSessionPhase::Closed
    );
}

#[test]
fn us_holiday_is_closed_all_day_and_carries_no_trading_day() {
    let cal = nyse();
    // Thanksgiving 2026-11-26, 16:30 ET = 21:30Z → Python `us_phase` = "closed".
    assert_eq!(
        cal.session_state(utc_ns(2026, 11, 26, 21, 30)).unwrap(),
        SessionState::Closed
    );
    assert_eq!(cal.trading_day(utc_ns(2026, 11, 26, 21, 30)).unwrap(), None);
    // The early-close day before it is an open day that closes short.
    let td = cal
        .trading_day(utc_ns(2026, 11, 27, 16, 0))
        .unwrap()
        .unwrap();
    assert_eq!(td.market, MarketId::Us);
    assert_eq!(td.date, day(2026, 11, 27));
    assert!(td.early_close);
}

#[test]
fn us_latest_completed_session_follows_the_regular_close() {
    let cal = nyse();
    // Python `us_market_clock.latest_completed_session`:
    //   2026-11-27T17:59Z (12:59 ET) → 2026-11-25
    //   2026-11-27T18:00Z (13:00 ET, early close) → 2026-11-27
    //   2026-11-26T21:30Z (Thanksgiving 16:30 ET) → 2026-11-25
    assert_eq!(
        cal.latest_completed_session(utc_ns(2026, 11, 27, 17, 59))
            .unwrap(),
        Some(day(2026, 11, 25))
    );
    assert_eq!(
        cal.latest_completed_session(utc_ns(2026, 11, 27, 18, 0))
            .unwrap(),
        Some(day(2026, 11, 27))
    );
    assert_eq!(
        cal.latest_completed_session(utc_ns(2026, 11, 26, 21, 30))
            .unwrap(),
        Some(day(2026, 11, 25))
    );
    // A lookback too short to contain a completed session yields None rather
    // than an invented date.
    let myopic = nyse().with_lookback_days(0);
    assert_eq!(
        myopic
            .latest_completed_session(utc_ns(2026, 11, 26, 21, 30))
            .unwrap(),
        None
    );
}

#[test]
fn us_market_tz_and_revision_are_reported() {
    assert_eq!(market_tz(MarketId::Us), chrono_tz::America::New_York);
    assert_eq!(market_tz(MarketId::Kr), chrono_tz::Asia::Seoul);
    assert_eq!(nyse().market(), MarketId::Us);
    assert_eq!(nyse().revision().as_str(), "nyse-rule7.2+adhoc@2026-09-20");
}

// ── 4. the trading-day axis ─────────────────────────────────────────────────

#[test]
fn kr_trading_days_between_matches_python() {
    let cal = kr_september_2026();
    // Python `trading_days_between("KR", "2026-09-14", "2026-09-25")` = 7
    // (09-15,16,17,18,21,22,23 — the start day is not counted).
    assert_eq!(
        trading_days_between(&cal, day(2026, 9, 14), day(2026, 9, 25)).unwrap(),
        Some(7)
    );
    // Same day → 0 trading days held.
    assert_eq!(
        trading_days_between(&cal, day(2026, 9, 18), day(2026, 9, 18)).unwrap(),
        Some(0)
    );
    // The end day counts when it is open; the start day never does.
    assert_eq!(
        trading_days_between(&cal, day(2026, 9, 17), day(2026, 9, 18)).unwrap(),
        Some(1)
    );
}

#[test]
fn kr_add_trading_days_matches_python_and_inverts_the_count() {
    let cal = kr_september_2026();
    // Python `add_trading_days("KR", "2026-09-14", 5)` = "2026-09-21".
    assert_eq!(
        add_trading_days(&cal, day(2026, 9, 14), 5).unwrap(),
        Some(day(2026, 9, 21))
    );
    // Zero trading days leaves the date alone.
    assert_eq!(
        add_trading_days(&cal, day(2026, 9, 18), 0).unwrap(),
        Some(day(2026, 9, 18))
    );
    // Inverse property over the whole covered span.
    for n in 1..=7u32 {
        let arrival = add_trading_days(&cal, day(2026, 9, 14), n)
            .unwrap()
            .expect("inside the table");
        assert_eq!(
            trading_days_between(&cal, day(2026, 9, 14), arrival).unwrap(),
            Some(n),
            "n = {n}"
        );
    }
}

#[test]
fn an_unknown_day_makes_the_whole_span_unknown() {
    let cal = kr_september_2026();
    // 2026-10-01 is outside the table: the count is UNKNOWN, not a partial 12.
    assert_eq!(
        trading_days_between(&cal, day(2026, 9, 14), day(2026, 10, 1)).unwrap(),
        None
    );
    // Walking off the end of the table is unknown too, never a fabricated date.
    assert_eq!(add_trading_days(&cal, day(2026, 9, 14), 20).unwrap(), None);
}

#[test]
fn an_inverted_span_is_refused() {
    let cal = kr_september_2026();
    assert!(matches!(
        trading_days_between(&cal, day(2026, 9, 18), day(2026, 9, 17)),
        Err(KernelError::InvalidParameter { name: "end", .. })
    ));
}

#[test]
fn us_axis_matches_python_over_the_july_4_weekend() {
    let cal = nyse();
    // Python: trading_days_between("US","2026-07-02","2026-07-06") = 1
    //   07-03 = observed Independence Day (7/4 Sat), 07-04/05 = weekend.
    assert_eq!(
        trading_days_between(&cal, day(2026, 7, 2), day(2026, 7, 6)).unwrap(),
        Some(1)
    );
    // Python: add_trading_days("US","2026-07-02",1) = "2026-07-06"
    assert_eq!(
        add_trading_days(&cal, day(2026, 7, 2), 1).unwrap(),
        Some(day(2026, 7, 6))
    );
    // Python: add_trading_days("US","2026-07-02",3) = "2026-07-08"
    assert_eq!(
        add_trading_days(&cal, day(2026, 7, 2), 3).unwrap(),
        Some(day(2026, 7, 8))
    );
    // Python: trading_days_between("US","2025-01-08","2025-01-10") = 1
    //   2025-01-09 = the Carter mourning day.
    assert_eq!(
        trading_days_between(&cal, day(2025, 1, 8), day(2025, 1, 10)).unwrap(),
        Some(1)
    );
    // Python: trading_days_between("US","2026-11-25","2026-11-30") = 2
    //   11-26 Thanksgiving closed, 11-27 short (still a trading day), 11-30 Mon.
    assert_eq!(
        trading_days_between(&cal, day(2026, 11, 25), day(2026, 11, 30)).unwrap(),
        Some(2)
    );
}

// ── 5. malformed input ──────────────────────────────────────────────────────

#[test]
fn a_local_minute_outside_the_civil_day_is_refused() {
    assert!(matches!(
        LocalMinute::new(24, 0),
        Err(KernelError::InvalidParameter { name: "hour", .. })
    ));
    assert!(matches!(
        LocalMinute::new(9, 60),
        Err(KernelError::InvalidParameter { name: "minute", .. })
    ));
    let last = LocalMinute::new(23, 59).unwrap();
    assert_eq!(
        last.minutes_since_midnight() + 1,
        LocalMinute::MINUTES_PER_DAY
    );
}

#[test]
fn a_session_table_must_declare_a_range_that_holds_its_days() {
    // Inverted range.
    assert!(matches!(
        TradingDaySet::kr(BTreeSet::new(), (day(2026, 9, 30), day(2026, 9, 14)), "r"),
        Err(KernelError::InvalidParameter { name: "range", .. })
    ));
    // An open day outside the declared range would answer UNKNOWN for a day the
    // table actually knows — refused at construction instead.
    assert!(matches!(
        TradingDaySet::kr(
            days(&[(2026, 9, 14), (2026, 10, 15)]),
            (day(2026, 9, 14), day(2026, 9, 30)),
            "r"
        ),
        Err(KernelError::InvalidParameter {
            name: "open_days",
            ..
        })
    ));
}

#[test]
fn an_ad_hoc_closure_overrides_a_table_that_calls_the_day_open() {
    // 2026-06-03 and 2026-07-17 are the two KR dates the packaged calendar
    // calls open and on which nothing traded.
    let cal = TradingDaySet::kr(
        days(&[(2026, 6, 2), (2026, 6, 3), (2026, 6, 4)]),
        (day(2026, 6, 1), day(2026, 6, 5)),
        "xkrx-stale",
    )
    .unwrap();
    assert_eq!(cal.is_open_day(day(2026, 6, 3)), Some(false));
    assert_eq!(cal.is_open_day(day(2026, 6, 2)), Some(true));
    assert_eq!(
        cal.session_state(kst_ns(2026, 6, 3, 10, 0)).unwrap(),
        SessionState::Closed
    );
    // …and the axis skips it.
    assert_eq!(
        trading_days_between(&cal, day(2026, 6, 2), day(2026, 6, 4)).unwrap(),
        Some(1)
    );
    // The closure is also excluded from the completed-session answer.
    assert_eq!(
        cal.latest_completed_session(kst_ns(2026, 6, 4, 10, 0))
            .unwrap(),
        Some(day(2026, 6, 2))
    );
}
