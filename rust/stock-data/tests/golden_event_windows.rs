//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): `event_windows` parity.
//!
//! Three layers of evidence, per `IMP-20-KERNEL.md` §11:
//!
//! 1. **Hand calculation.** Second Thursdays, quarter ends, statutory
//!    deadlines and the MSCI execution sessions for the 2026 quarters are
//!    written out as dates, so a change in the arithmetic shows up as a diff
//!    against the calendar rather than against itself.
//! 2. **Python parity.** Every instant and every nanosecond literal below was
//!    measured by running `stockbot/market_data/event_windows.py` in the
//!    repository venv (`.venv/Scripts/python.exe`) over the same fixture
//!    calendar; the probe output is recorded in the S8 B worker report.
//! 3. **Boundary / malformed / unknown.** Inclusive window edges to the
//!    minute, unreadable ledger rows, a closed day, an unknown open-day
//!    verdict and a missing calendar.
//!
//! The fixture calendar is an injected [`TradingDaySet`] over
//! 2026-08-01..2027-03-31: weekdays are open except 2026-09-24/25 (Chuseok,
//! the measured closure already pinned in `golden_calendar.rs`), 2026-10-09,
//! 2026-12-25 and 2027-03-01. Outside that range the verdict is `None`, which
//! is what the unknown-day tests exercise.

use std::collections::BTreeSet;

use chrono::{Datelike, NaiveDate};
use stock_data::calendar::TradingDaySet;
use stock_data::event_windows::{
    EARNINGS_SEASON_LEAD_DAYS, EventKind, EventWindowScan, MSCI_ANNOUNCED_EFFECTIVE_DATES,
    MSCI_DATES_SOURCE, MacroReleaseRow, MsciVerdict, OPEN_DAY_SCAN_DAYS, OpenDaySearch,
    STATUTORY_ANNUAL_DAYS, STATUTORY_QUARTER_DAYS, TAG_PREFIX, UnresolvedReason, WindowKind,
    WindowSource, active_event_windows, kr_overnight_carry_end, kr_session_tail_start,
    msci_announced_effective_dates, msci_rebalance_session, next_open_day, previous_open_day,
    quarter_end_on_or_before, statutory_filing_days, window_spec,
};
use stock_domain::market::MarketId;

// ── fixture helpers ─────────────────────────────────────────────────────────

fn day(year: i32, month: u32, date: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, date).expect("fixture date is civil")
}

fn days(spec: &[(i32, u32, u32)]) -> BTreeSet<NaiveDate> {
    spec.iter().map(|(y, m, d)| day(*y, *m, *d)).collect()
}

/// KST wall clock → UTC nanoseconds. KST is UTC+09:00 all year (no DST), which
/// is why this helper may subtract a constant.
fn kst_ns(year: i32, month: u32, date: u32, hour: u32, minute: u32) -> i64 {
    day(year, month, date)
        .and_hms_opt(hour, minute, 0)
        .expect("fixture time is civil")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("fixture instant is representable")
        - 9 * 3_600 * 1_000_000_000
}

/// UTC wall clock → UTC nanoseconds.
fn utc_ns(year: i32, month: u32, date: u32, hour: u32, minute: u32) -> i64 {
    day(year, month, date)
        .and_hms_opt(hour, minute, 0)
        .expect("fixture time is civil")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("fixture instant is representable")
}

const MINUTE_NS: i64 = 60 * 1_000_000_000;

/// Injected KR session table, identical to the Python probe's `is_open_day`.
fn kr_fixture() -> TradingDaySet {
    let (start, end) = (day(2026, 8, 1), day(2027, 3, 31));
    let holidays = days(&[
        (2026, 9, 24),
        (2026, 9, 25),
        (2026, 10, 9),
        (2026, 12, 25),
        (2027, 3, 1),
    ]);
    let mut open = BTreeSet::new();
    let mut cursor = start;
    while cursor <= end {
        if cursor.weekday().num_days_from_monday() < 5 && !holidays.contains(&cursor) {
            open.insert(cursor);
        }
        cursor = cursor
            .succ_opt()
            .expect("fixture range stays representable");
    }
    TradingDaySet::kr(open, (start, end), "fixture@s8b-event-windows")
        .expect("fixture table is well formed")
}

fn row(
    kind: &str,
    country: Option<&str>,
    scheduled_at_utc_ns: Option<i64>,
    event_id: Option<&str>,
) -> MacroReleaseRow {
    MacroReleaseRow {
        kind: kind.to_string(),
        country: country.map(str::to_string),
        scheduled_at_utc_ns,
        event_id: event_id.map(str::to_string),
    }
}

/// One line per active window, in the order the scan produced them.
fn rendered(scan: &EventWindowScan) -> Vec<String> {
    scan.windows()
        .iter()
        .map(|window| {
            format!(
                "{} {} {} {} {}",
                window.event_kind.code(),
                window.window_kind.code(),
                window.starts_at_ns,
                window.ends_at_ns,
                window.source.render()
            )
        })
        .collect()
}

fn scan_kr(now_ns: i64, rows: &[MacroReleaseRow]) -> EventWindowScan {
    let calendar = kr_fixture();
    active_event_windows(now_ns, MarketId::Kr, rows, Some(&calendar))
        .expect("fixture instants stay in range")
}

fn scan_us(now_ns: i64, rows: &[MacroReleaseRow]) -> EventWindowScan {
    active_event_windows(now_ns, MarketId::Us, rows, None).expect("fixture instants stay in range")
}

// ── 1. vocabulary ───────────────────────────────────────────────────────────

#[test]
fn event_kind_codes_match_the_python_tuple() {
    let codes: Vec<&str> = EventKind::ALL.iter().map(|k| k.code()).collect();
    assert_eq!(
        codes,
        vec![
            "US_FOMC",
            "US_CPI",
            "US_CORE_CPI",
            "US_NFP",
            "US_PPI",
            "US_PCE",
            "US_GDP",
            "KR_CPI",
            "KR_EMPLOYMENT",
            "KR_INDUSTRIAL_ACTIVITY",
            "KR_OPTION_EXPIRY",
            "KR_QUAD_WITCHING",
            "KR_MSCI_REBALANCE",
            "KR_EARNINGS_SEASON",
        ]
    );
    let tags: Vec<String> = EventKind::ALL.iter().map(|k| k.tag()).collect();
    assert_eq!(tags[0], "EVENT_WINDOW_US_FOMC");
    assert_eq!(tags[13], "EVENT_WINDOW_KR_EARNINGS_SEASON");
    assert!(tags.iter().all(|tag| tag.starts_with(TAG_PREFIX)));
    assert_eq!(
        WindowKind::ALL.map(WindowKind::code),
        ["PRE", "POST", "SESSION"]
    );
}

#[test]
fn window_widths_match_the_python_table() {
    // FOMC = decision + press conference, so the tail is longer.
    let fomc = window_spec(EventKind::UsFomc).expect("FOMC has a spec");
    assert_eq!((fomc.pre_minutes, fomc.post_minutes), (180, 120));
    for kind in [
        EventKind::UsCpi,
        EventKind::UsCoreCpi,
        EventKind::UsNfp,
        EventKind::UsPpi,
        EventKind::UsPce,
        EventKind::UsGdp,
        EventKind::KrCpi,
        EventKind::KrEmployment,
        EventKind::KrIndustrialActivity,
    ] {
        let spec = window_spec(kind).expect("ledger kind has a spec");
        assert_eq!((spec.pre_minutes, spec.post_minutes), (60, 60), "{kind:?}");
    }
    // The four rule-derived kinds have no scheduled instant and no width.
    for kind in [
        EventKind::KrOptionExpiry,
        EventKind::KrQuadWitching,
        EventKind::KrMsciRebalance,
        EventKind::KrEarningsSeason,
    ] {
        assert!(window_spec(kind).is_none(), "{kind:?}");
    }
    assert_eq!(
        EventKind::from_ledger(MarketId::Us, "CPI"),
        Some(EventKind::UsCpi)
    );
    assert_eq!(
        EventKind::from_ledger(MarketId::Kr, "CPI"),
        Some(EventKind::KrCpi)
    );
    // The ledger uses one `kind` for both countries; the prefix keeps the two
    // measurement cohorts apart and refuses the combination that does not exist.
    assert_eq!(EventKind::from_ledger(MarketId::Kr, "FOMC"), None);
}

#[test]
fn kr_only_boundaries_are_the_python_literals() {
    let tail = kr_session_tail_start().expect("14:50 is a civil minute");
    assert_eq!((tail.hour(), tail.minute()), (14, 50));
    let carry_end = kr_overnight_carry_end().expect("10:00 is a civil minute");
    assert_eq!((carry_end.hour(), carry_end.minute()), (10, 0));
    assert_eq!(
        (
            STATUTORY_QUARTER_DAYS,
            STATUTORY_ANNUAL_DAYS,
            EARNINGS_SEASON_LEAD_DAYS,
            OPEN_DAY_SCAN_DAYS
        ),
        (45, 90, 14, 10)
    );
}

// ── 2. hand-calculated date arithmetic ──────────────────────────────────────

#[test]
fn quarter_ends_and_statutory_deadlines_match_the_hand_calculation() {
    // (probe date, quarter end, filing days) — Python probe, 2026-09-20.
    let cases = [
        ((2026, 9, 20), (2026, 6, 30), STATUTORY_QUARTER_DAYS),
        ((2026, 8, 14), (2026, 6, 30), STATUTORY_QUARTER_DAYS),
        ((2026, 3, 31), (2026, 3, 31), STATUTORY_QUARTER_DAYS),
        ((2026, 3, 17), (2025, 12, 31), STATUTORY_ANNUAL_DAYS),
        ((2026, 1, 1), (2025, 12, 31), STATUTORY_ANNUAL_DAYS),
        ((2026, 12, 31), (2026, 12, 31), STATUTORY_ANNUAL_DAYS),
    ];
    for ((py, pm, pd), (qy, qm, qd), filing_days) in cases {
        let probe = day(py, pm, pd);
        let quarter_end = quarter_end_on_or_before(probe).expect("quarter ends are civil dates");
        assert_eq!(quarter_end, day(qy, qm, qd), "{probe}");
        assert_eq!(statutory_filing_days(quarter_end), filing_days, "{probe}");
    }
    // Q2 2026: 06-30 + 45 = 08-14 deadline, season opens 07-31 (hand check).
    let q2 = quarter_end_on_or_before(day(2026, 9, 20)).expect("civil");
    assert_eq!(
        q2.checked_add_days(chrono::Days::new(45)).expect("civil"),
        day(2026, 8, 14)
    );
    // Q4 2025: 12-31 + 90 = 2026-03-31 deadline, season opens 03-17.
    let q4 = quarter_end_on_or_before(day(2026, 3, 17)).expect("civil");
    assert_eq!(
        q4.checked_add_days(chrono::Days::new(90)).expect("civil"),
        day(2026, 3, 31)
    );
}

#[test]
fn msci_execution_sessions_match_the_announced_table() {
    let announced = msci_announced_effective_dates().expect("announced dates are civil");
    assert_eq!(announced.len(), MSCI_ANNOUNCED_EFFECTIVE_DATES.len());
    assert_eq!(announced[0], day(2026, 8, 31));
    assert_eq!(*announced.last().expect("non-empty"), day(2028, 9, 1));

    let calendar = kr_fixture();
    // 2026 quarters, hand-checked: 08-31 is a Monday and open, so the review
    // executes that day; 12-01 is a Tuesday and open. Neighbouring days are not
    // execution sessions.
    let verdict = |d: NaiveDate| msci_rebalance_session(d, &calendar).expect("civil dates");
    assert_eq!(verdict(day(2026, 8, 31)), MsciVerdict::RebalanceSession);
    assert_eq!(verdict(day(2026, 8, 30)), MsciVerdict::NotRebalanceSession);
    assert_eq!(verdict(day(2026, 9, 1)), MsciVerdict::NotRebalanceSession);
    assert_eq!(verdict(day(2026, 12, 1)), MsciVerdict::RebalanceSession);
    assert_eq!(verdict(day(2026, 12, 2)), MsciVerdict::NotRebalanceSession);
    // 2027-03-01 is a holiday in the fixture, so the rebalance prints on 03-02.
    assert_eq!(verdict(day(2027, 3, 1)), MsciVerdict::NotRebalanceSession);
    assert_eq!(verdict(day(2027, 3, 2)), MsciVerdict::RebalanceSession);
}

#[test]
fn msci_past_the_announced_horizon_is_unresolved_not_guessed() {
    let calendar = kr_fixture();
    assert_eq!(
        msci_rebalance_session(day(2028, 9, 2), &calendar).expect("civil"),
        MsciVerdict::Unresolved(UnresolvedReason::MsciDatesBeyondAnnouncedHorizon {
            today: day(2028, 9, 2),
            horizon: day(2028, 9, 1),
        })
    );
    // Inside the horizon but the walk reaches a date the fixture table does not
    // cover: unknown is reported, never folded into "not a rebalance session".
    assert_eq!(
        msci_rebalance_session(day(2028, 9, 1), &calendar).expect("civil"),
        MsciVerdict::Unresolved(UnresolvedReason::KrCalendarUnknown(day(2027, 5, 28)))
    );
}

#[test]
fn unresolved_messages_are_the_python_strings() {
    assert_eq!(
        UnresolvedReason::MsciDatesBeyondAnnouncedHorizon {
            today: day(2028, 9, 2),
            horizon: day(2028, 9, 1),
        }
        .message(),
        "MSCI_DATES_BEYOND_ANNOUNCED_HORIZON: 2028-09-02 > 2028-09-01 — 다음 8회 공표로 표 갱신 필요"
    );
    assert_eq!(
        UnresolvedReason::KrCalendarUnknown(day(2027, 5, 28)).message(),
        "KR_CALENDAR_UNKNOWN: 2027-05-28 개장 여부가 KR 거래일 달력에 없음"
    );
    assert_eq!(
        UnresolvedReason::KrCalendarUnknownRuleWindows(day(2027, 4, 1)).message(),
        "KR_CALENDAR_UNKNOWN: 2027-04-01 개장 여부가 KR 거래일 달력에 없음 — 규칙 창 판정 보류"
    );
    assert_eq!(
        UnresolvedReason::KrCalendarNotInjected.message(),
        "KR_CALENDAR_NOT_INJECTED: 휴장 캘린더 미주입 — 규칙 창 판정 보류"
    );
    assert_eq!(
        UnresolvedReason::LedgerRowUnusable { rows: 3 }.message(),
        "LEDGER_ROW_UNUSABLE: 예정 시각을 못 읽은 발표 행 3건"
    );
    assert_eq!(
        UnresolvedReason::KrCalendarNoOpenDayBefore {
            day: day(2026, 9, 10),
            max_back: OPEN_DAY_SCAN_DAYS,
        }
        .message(),
        "KR_CALENDAR_NO_OPEN_DAY: 2026-09-10 이전 10일 내 개장일 없음"
    );
    assert_eq!(
        UnresolvedReason::KrCalendarNoOpenDayAfter {
            day: day(2026, 9, 10),
            max_forward: OPEN_DAY_SCAN_DAYS,
        }
        .message(),
        "KR_CALENDAR_NO_OPEN_DAY: 2026-09-10 이후 10일 내 개장일 없음"
    );
    // The prefix vocabulary is stable independently of the rendered sentence.
    assert_eq!(
        UnresolvedReason::KrCalendarUnknownRuleWindows(day(2027, 4, 1)).code(),
        "KR_CALENDAR_UNKNOWN"
    );
}

#[test]
fn open_day_walks_skip_holidays_and_report_unknown() {
    let calendar = kr_fixture();
    // 2026-09-26/27 are a weekend; the previous open day is Friday 09-25 —
    // except 09-24/25 are Chuseok, so the walk lands on Wednesday 09-23.
    assert_eq!(
        previous_open_day(day(2026, 9, 27), &calendar),
        OpenDaySearch::Found(day(2026, 9, 23))
    );
    assert_eq!(
        next_open_day(day(2026, 9, 24), &calendar),
        OpenDaySearch::Found(day(2026, 9, 28))
    );
    // An open day is returned as itself, not skipped.
    assert_eq!(
        previous_open_day(day(2026, 9, 23), &calendar),
        OpenDaySearch::Found(day(2026, 9, 23))
    );
    // Outside the injected range the verdict is unknown, and the walk stops
    // instead of counting the day either way.
    assert_eq!(
        previous_open_day(day(2026, 7, 31), &calendar),
        OpenDaySearch::Unresolved(UnresolvedReason::KrCalendarUnknown(day(2026, 7, 31)))
    );
    assert_eq!(
        next_open_day(day(2027, 4, 1), &calendar),
        OpenDaySearch::Unresolved(UnresolvedReason::KrCalendarUnknown(day(2027, 4, 1)))
    );
}

// ── 3. ledger windows (Python-measured instants) ────────────────────────────

/// 2026-09-16 18:00 UTC = 14:00 ET, the FOMC decision.
const FOMC_NS: i64 = 1_789_581_600_000_000_000;

#[test]
fn us_ledger_window_edges_are_inclusive() {
    assert_eq!(FOMC_NS, utc_ns(2026, 9, 16, 18, 0));
    let rows = [row("FOMC", Some("US"), Some(FOMC_NS), Some("fomc-2026-09"))];

    // PRE spans [-180m, scheduled], both ends inclusive.
    assert_eq!(
        rendered(&scan_us(FOMC_NS - 180 * MINUTE_NS, &rows)),
        vec!["US_FOMC PRE 1789570800000000000 1789581600000000000 LEDGER:fomc-2026-09"]
    );
    assert_eq!(
        rendered(&scan_us(FOMC_NS, &rows)),
        vec!["US_FOMC PRE 1789570800000000000 1789581600000000000 LEDGER:fomc-2026-09"]
    );
    assert!(
        scan_us(FOMC_NS - 181 * MINUTE_NS, &rows)
            .windows()
            .is_empty()
    );

    // POST spans (scheduled, +120m].
    assert_eq!(
        rendered(&scan_us(FOMC_NS + 120 * MINUTE_NS, &rows)),
        vec!["US_FOMC POST 1789581600000000000 1789588800000000000 LEDGER:fomc-2026-09"]
    );
    assert!(
        scan_us(FOMC_NS + 121 * MINUTE_NS, &rows)
            .windows()
            .is_empty()
    );

    let scan = scan_us(FOMC_NS, &rows);
    assert_eq!(scan.event_kinds(), vec![EventKind::UsFomc]);
    assert_eq!(scan.tags(), vec!["EVENT_WINDOW_US_FOMC"]);
    assert!(scan.unresolved().is_empty());
}

#[test]
fn legacy_row_without_country_is_treated_as_us() {
    let scheduled = kst_ns(2026, 9, 10, 14, 30);
    assert_eq!(scheduled, 1_789_018_200_000_000_000);
    let rows = [row("CPI", None, Some(scheduled), None)];
    // event_id absent → the event kind is the source identifier.
    assert_eq!(
        rendered(&scan_us(kst_ns(2026, 9, 10, 15, 0), &rows)),
        vec!["US_CPI POST 1789018200000000000 1789021800000000000 LEDGER:US_CPI"]
    );
}

#[test]
fn unusable_ledger_rows_are_counted_once_and_never_widen_a_window() {
    let rows = [
        row("CPI", Some("US"), None, Some("a")), // unreadable instant
        row("CPI", Some("US"), None, Some("b")), // naive string → None
        row("CPI", Some("KR"), None, Some("c")), // KR row, unreadable
        row("UNKNOWN_KIND", Some("US"), None, Some("d")), // outside the vocabulary
        row("", Some("US"), None, Some("e")),    // no kind
        row("CPI", Some("JP"), None, Some("f")), // unknown country
    ];
    let now = kst_ns(2026, 9, 10, 15, 0);

    // Three rows carry a tracked kind and no instant. The KR row counts even on
    // the US axis, because the count precedes the market filter in the original.
    let us = scan_us(now, &rows);
    assert!(us.windows().is_empty());
    assert_eq!(
        us.unresolved_messages(),
        vec!["LEDGER_ROW_UNUSABLE: 예정 시각을 못 읽은 발표 행 3건"]
    );

    // On the KR axis the same count stands beside the live rule windows.
    let kr = scan_kr(now, &rows);
    assert_eq!(
        rendered(&kr),
        vec![
            "KR_QUAD_WITCHING SESSION 1788998400000000000 1789021800000000000 RULE:KR_QUAD_WITCHING",
            "KR_OPTION_EXPIRY SESSION 1789019400000000000 1789021800000000000 RULE:KR_OPTION_EXPIRY",
        ]
    );
    assert_eq!(
        kr.unresolved_messages(),
        vec!["LEDGER_ROW_UNUSABLE: 예정 시각을 못 읽은 발표 행 3건"]
    );
}

// ── 4. KR overnight carry window ────────────────────────────────────────────

#[test]
fn overnight_carry_window_covers_the_kr_open_hour() {
    // FOMC printed 03:00 KST; a KR decision can only meet it at the open.
    let scheduled = kst_ns(2026, 9, 17, 3, 0);
    let rows = [row(
        "FOMC",
        Some("US"),
        Some(scheduled),
        Some("fomc-2026-09"),
    )];
    let expected =
        vec!["US_FOMC SESSION 1789603200000000000 1789606800000000000 LEDGER:fomc-2026-09"];

    assert_eq!(
        rendered(&scan_kr(kst_ns(2026, 9, 17, 9, 0), &rows)),
        expected
    );
    assert_eq!(
        rendered(&scan_kr(kst_ns(2026, 9, 17, 10, 0), &rows)),
        expected
    );
    assert!(
        scan_kr(kst_ns(2026, 9, 17, 10, 1), &rows)
            .windows()
            .is_empty()
    );
    assert!(
        scan_kr(kst_ns(2026, 9, 17, 8, 59), &rows)
            .windows()
            .is_empty()
    );
}

#[test]
fn overnight_carry_only_covers_releases_after_the_previous_close() {
    let now = kst_ns(2026, 9, 17, 9, 30);
    let carry = |scheduled: i64| {
        let rows = [row("CPI", Some("US"), Some(scheduled), Some("cpi-x"))];
        rendered(&scan_kr(now, &rows))
    };
    // 15:30 KST yesterday is the previous close; the eligibility span is
    // (prev_close, today's open], so the boundary itself is excluded.
    assert!(carry(kst_ns(2026, 9, 16, 15, 30)).is_empty());
    assert_eq!(
        carry(kst_ns(2026, 9, 16, 15, 31)),
        vec!["US_CPI SESSION 1789603200000000000 1789606800000000000 LEDGER:cpi-x"]
    );
    // A release exactly at the open is both a POST arm and a carry window; they
    // share a start, and the sort puts "POST" before "SESSION" by contract
    // string, not by declaration order.
    assert_eq!(
        carry(kst_ns(2026, 9, 17, 9, 0)),
        vec![
            "US_CPI POST 1789603200000000000 1789606800000000000 LEDGER:cpi-x",
            "US_CPI SESSION 1789603200000000000 1789606800000000000 LEDGER:cpi-x",
        ]
    );
    // One minute after the open it is no longer an overnight release.
    assert_eq!(
        carry(kst_ns(2026, 9, 17, 9, 1)),
        vec!["US_CPI POST 1789603260000000000 1789606860000000000 LEDGER:cpi-x"]
    );
}

// ── 5. KR rule windows ──────────────────────────────────────────────────────

#[test]
fn expiry_and_quad_witching_windows_follow_the_session_clock() {
    // 2026-09-10 is the second Thursday of September, a witching month.
    let witching =
        "KR_QUAD_WITCHING SESSION 1788998400000000000 1789021800000000000 RULE:KR_QUAD_WITCHING";
    let expiry =
        "KR_OPTION_EXPIRY SESSION 1789019400000000000 1789021800000000000 RULE:KR_OPTION_EXPIRY";

    // Witching covers the whole session (09:00-15:30); the expiry tail opens at
    // 14:50 — being an expiry day is not the same as being inside its window.
    assert_eq!(
        rendered(&scan_kr(kst_ns(2026, 9, 10, 9, 0), &[])),
        vec![witching]
    );
    assert_eq!(
        rendered(&scan_kr(kst_ns(2026, 9, 10, 14, 49), &[])),
        vec![witching]
    );
    assert_eq!(
        rendered(&scan_kr(kst_ns(2026, 9, 10, 14, 50), &[])),
        vec![witching, expiry]
    );
    // 15:30 is the closing auction; both ends are inclusive.
    assert_eq!(
        rendered(&scan_kr(kst_ns(2026, 9, 10, 15, 30), &[])),
        vec![witching, expiry]
    );
    assert!(
        scan_kr(kst_ns(2026, 9, 10, 15, 31), &[])
            .windows()
            .is_empty()
    );

    let scan = scan_kr(kst_ns(2026, 9, 10, 14, 50), &[]);
    assert_eq!(
        scan.tags(),
        vec![
            "EVENT_WINDOW_KR_OPTION_EXPIRY",
            "EVENT_WINDOW_KR_QUAD_WITCHING"
        ]
    );

    // October's second Thursday (10-08) is not a witching month: expiry only.
    assert_eq!(
        rendered(&scan_kr(kst_ns(2026, 10, 8, 14, 55), &[])),
        vec![
            "KR_OPTION_EXPIRY SESSION 1791438600000000000 1791441000000000000 RULE:KR_OPTION_EXPIRY"
        ]
    );
    // A day that is not an expiry day produces nothing at the same clock time.
    assert!(
        scan_kr(kst_ns(2026, 10, 7, 14, 55), &[])
            .windows()
            .is_empty()
    );
}

#[test]
fn msci_window_is_the_announced_session_tail() {
    let scan = scan_kr(kst_ns(2026, 8, 31, 15, 0), &[]);
    assert_eq!(
        rendered(&scan),
        vec![format!(
            "KR_MSCI_REBALANCE SESSION 1788155400000000000 1788157800000000000 ANNOUNCED:{MSCI_DATES_SOURCE}"
        )]
    );
    assert_eq!(
        scan.windows()[0].source,
        WindowSource::Announced(MSCI_DATES_SOURCE)
    );
    // 14:49 is one minute before the tail opens.
    assert!(
        scan_kr(kst_ns(2026, 8, 31, 14, 49), &[])
            .windows()
            .is_empty()
    );
}

#[test]
fn earnings_season_window_tracks_the_statutory_deadline() {
    // Q2 2026 deadline = 06-30 + 45 = 08-14; the window opens 14 days earlier.
    let scan = scan_kr(kst_ns(2026, 8, 14, 10, 30), &[]);
    assert_eq!(
        rendered(&scan),
        vec![
            "KR_EARNINGS_SEASON SESSION 1786665600000000000 1786689000000000000 RULE:KR_EARNINGS_SEASON:2026-06-30"
        ]
    );
    assert_eq!(
        scan.windows()[0].source,
        WindowSource::RuleQuarter {
            kind: EventKind::KrEarningsSeason,
            quarter_end: day(2026, 6, 30),
        }
    );
    // Monday 08-17 is past the deadline.
    assert!(
        scan_kr(kst_ns(2026, 8, 17, 10, 30), &[])
            .windows()
            .is_empty()
    );
}

// ── 6. unknown / missing / closed ───────────────────────────────────────────

#[test]
fn an_unknown_open_day_suspends_the_rule_windows_with_a_reason() {
    // 2027-04-01 is outside the injected table. Python does not raise: it
    // returns zero windows **and** the reason, so the caller cannot mistake
    // "cannot tell" for "nothing scheduled". The port keeps that contract —
    // `KernelError::CalendarUnknown` is deliberately not used here.
    let scan = scan_kr(kst_ns(2027, 4, 1, 15, 0), &[]);
    assert!(scan.windows().is_empty());
    assert_eq!(
        scan.unresolved(),
        [UnresolvedReason::KrCalendarUnknownRuleWindows(day(
            2027, 4, 1
        ))]
    );
    assert_eq!(
        scan.unresolved_messages(),
        vec![
            "KR_CALENDAR_UNKNOWN: 2027-04-01 개장 여부가 KR 거래일 달력에 없음 — 규칙 창 판정 보류"
        ]
    );
}

#[test]
fn a_missing_calendar_suspends_the_rule_windows_with_a_reason() {
    let scan = active_event_windows(kst_ns(2026, 9, 10, 15, 0), MarketId::Kr, &[], None)
        .expect("no calendar work is attempted");
    assert!(scan.windows().is_empty());
    assert_eq!(scan.unresolved(), [UnresolvedReason::KrCalendarNotInjected]);
}

#[test]
fn a_closed_day_has_no_session_window_and_no_reason() {
    // Chuseok 2026-09-24: no window is a *fact*, not an unresolved verdict.
    let scan = scan_kr(kst_ns(2026, 9, 24, 15, 0), &[]);
    assert!(scan.windows().is_empty());
    assert!(scan.unresolved().is_empty());
}

#[test]
fn the_us_axis_never_takes_kr_rule_windows_or_kr_releases() {
    // Same instant as the KR expiry fixture: the US axis sees nothing, because
    // there is no transmission path from a KRX expiry to a US decision.
    let kr_release = [row(
        "CPI",
        Some("KR"),
        Some(kst_ns(2026, 9, 10, 14, 30)),
        Some("kr-cpi"),
    )];
    let scan = scan_us(kst_ns(2026, 9, 10, 15, 0), &kr_release);
    assert!(scan.windows().is_empty());
    assert!(scan.unresolved().is_empty());
    // The KR axis does see the KR release.
    assert_eq!(
        rendered(&scan_kr(kst_ns(2026, 9, 10, 15, 0), &kr_release))
            .into_iter()
            .filter(|line| line.starts_with("KR_CPI"))
            .collect::<Vec<_>>(),
        vec!["KR_CPI POST 1789018200000000000 1789021800000000000 LEDGER:kr-cpi"]
    );
}

#[test]
fn unresolved_reasons_are_deduplicated_in_first_appearance_order() {
    let scan = EventWindowScan::new(
        Vec::new(),
        vec![
            UnresolvedReason::LedgerRowUnusable { rows: 2 },
            UnresolvedReason::KrCalendarNotInjected,
            UnresolvedReason::LedgerRowUnusable { rows: 2 },
        ],
    );
    assert_eq!(
        scan.unresolved_messages(),
        vec![
            "LEDGER_ROW_UNUSABLE: 예정 시각을 못 읽은 발표 행 2건",
            "KR_CALENDAR_NOT_INJECTED: 휴장 캘린더 미주입 — 규칙 창 판정 보류",
        ]
    );
}
