//! The capital snapshot's USD/KRW rule: six hours at most, or the FX week's
//! closing rate while the FX market is closed (대표님 2026-10-05).

use stock_broker_view::ledger::{CAPITAL_FX_MAX_AGE_US, fx_verdict, fx_weekend_closure};

fn us(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .expect("instant")
        .timestamp_micros()
}

#[test]
fn the_closure_runs_friday_to_sunday_17_00_new_york_in_both_offsets() {
    // EDT: Friday 2026-10-02 17:00 = 21:00 UTC; EST: Friday 2026-12-04 17:00 = 22:00 UTC.
    let (start, end) = fx_weekend_closure(us("2026-10-03T12:00:00Z")).expect("Saturday is closed");
    assert_eq!(
        (start, end),
        (us("2026-10-02T21:00:00Z"), us("2026-10-04T21:00:00Z"))
    );
    let (start, _) = fx_weekend_closure(us("2026-12-05T12:00:00Z")).expect("winter Saturday");
    assert_eq!(start, us("2026-12-04T22:00:00Z"));
    assert!(
        fx_weekend_closure(us("2026-10-02T20:59:59Z")).is_none(),
        "Friday before the close"
    );
    assert!(
        fx_weekend_closure(us("2026-10-04T21:00:00Z")).is_none(),
        "Sunday at the reopen"
    );
    assert!(
        fx_weekend_closure(us("2026-10-07T12:00:00Z")).is_none(),
        "a Wednesday"
    );
}

#[test]
fn the_weeks_closing_rate_stands_through_the_closure_and_nothing_older_does() {
    let close_quote = us("2026-10-02T20:59:00Z");
    let saturday = us("2026-10-03T12:00:00Z");
    assert_eq!(
        fx_verdict(true, Some(saturday - close_quote), saturday),
        (true, "MARKET_CLOSED_CLOSE")
    );
    // Thursday's quote is not the week's close.
    let thursday = us("2026-10-01T20:00:00Z");
    assert_eq!(
        fx_verdict(true, Some(saturday - thursday), saturday),
        (false, "STALE")
    );
    // After the reopen the six-hour rule is back.
    let sunday_late = us("2026-10-04T23:00:00Z");
    assert_eq!(
        fx_verdict(true, Some(sunday_late - close_quote), sunday_late),
        (false, "STALE")
    );
}

#[test]
fn a_fresh_rate_is_ok_and_no_rate_is_missing() {
    let now = us("2026-10-07T03:00:00Z");
    assert_eq!(
        fx_verdict(true, Some(CAPITAL_FX_MAX_AGE_US), now),
        (true, "OK")
    );
    assert_eq!(
        fx_verdict(true, Some(CAPITAL_FX_MAX_AGE_US + 1), now),
        (false, "STALE")
    );
    assert_eq!(fx_verdict(true, None, now), (false, "STALE"));
    assert_eq!(fx_verdict(false, Some(0), now), (false, "MISSING"));
}
