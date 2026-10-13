//! Golden: the `STRATEGY.md` §2 US universe rule (`stock_strategy::us_universe`,
//! owner 2026-10-05) — market cap 3억 USD, the 20-session average official traded
//! value 1,000만 USD, a common stock KIS can address — over the window of sessions,
//! not of bars: a no-trade session counts 0, a session without a bar or without an
//! official value is not one of the sessions the mean is of (rule v2: five of them
//! at least, else not ready), and a floor failed on a known figure outranks an
//! input not known.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use stock_data::bar::Bar;
use stock_data::calendar::UsRuleCalendar;
use stock_domain::numeric::Fixed;
use stock_strategy::us_universe::{
    US_ADV_MIN_SESSIONS, US_ADV_SESSIONS, US_MIN_ADV_USD, US_MIN_MARKET_CAP_USD, UsListing,
    UsVerdict, WindowSession, session_window, us_universe,
};

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn price(raw: i64) -> Fixed {
    Fixed::new(raw, 4).expect("price")
}

/// A completed US daily bar at the market's price scale (4) whose official
/// traded value is `usd` dollars, or none.
fn traded(usd: Option<f64>) -> WindowSession {
    let turnover = usd.map(|usd| (usd * 10_000.0) as i64);
    WindowSession::Traded(
        Bar::with_turnover(
            1_759_000_000_000_000_000,
            price(500_000),
            price(510_000),
            price(495_000),
            price(505_000),
            200_000,
            turnover,
        )
        .expect("bar"),
    )
}

fn window(usd: f64) -> Vec<WindowSession> {
    (0..US_ADV_SESSIONS).map(|_| traded(Some(usd))).collect()
}

const LISTED: UsListing<'static> = UsListing {
    common_stock: true,
    kis_excd: Some("NAS"),
};

#[test]
fn a_liquid_common_stock_on_a_kis_venue_is_a_member() {
    let reading = us_universe(&window(12_000_000.0), Some(5.0e8), LISTED);
    assert_eq!(reading.verdict, UsVerdict::Member);
    assert_eq!(reading.adv_usd, Some(12_000_000.0));
    assert_eq!(reading.market_cap_usd, Some(5.0e8));
    assert_eq!(
        (
            reading.traded_sessions,
            reading.no_trade_sessions,
            reading.unofficial_sessions,
            reading.missing_sessions
        ),
        (20, 0, 0, 0)
    );
    assert_eq!(reading.why, None);
    // The floors are inclusive.
    let edge = us_universe(&window(US_MIN_ADV_USD), Some(US_MIN_MARKET_CAP_USD), LISTED);
    assert_eq!(edge.verdict, UsVerdict::Member);
}

/// A bar of no volume and no traded value: the collector's bar of a listed
/// name that did not trade.
fn untraded() -> WindowSession {
    WindowSession::Traded(
        Bar::with_turnover(
            1_759_000_000_000_000_000,
            price(500_000),
            price(500_000),
            price(500_000),
            price(500_000),
            0,
            None,
        )
        .expect("bar"),
    )
}

#[test]
fn the_average_is_over_sessions_and_a_no_trade_session_counts_zero() {
    let mut sessions = window(10_500_000.0);
    sessions[7] = WindowSession::NoTrade;
    let reading = us_universe(&sessions, Some(5.0e8), LISTED);
    // 19 × 10.5M / 20: the quiet session pulls the average under the floor.
    assert_eq!(reading.adv_usd, Some(19.0 * 10_500_000.0 / 20.0));
    assert_eq!(reading.verdict, UsVerdict::BelowAdv);
    assert_eq!(reading.no_trade_sessions, 1);
    assert_eq!(
        us_universe(&window(8_000_000.0), Some(5.0e8), LISTED).verdict,
        UsVerdict::BelowAdv
    );
    // A bar of no volume says the same as the statement: nothing traded.
    let mut quiet = window(10_500_000.0);
    quiet[7] = untraded();
    let reading = us_universe(&quiet, Some(5.0e8), LISTED);
    assert_eq!(reading.adv_usd, Some(19.0 * 10_500_000.0 / 20.0));
    assert_eq!(
        (
            reading.verdict,
            reading.traded_sessions,
            reading.no_trade_sessions,
            reading.unofficial_sessions
        ),
        (UsVerdict::BelowAdv, 19, 1, 0)
    );
}

/// The mean is over the sessions of a known official value, judged from five
/// of them (rule v2, owner decision 2026-10-13 05:0x — the KR gate's rule): a
/// session not received, or one whose bar carries no official value, is not
/// one of the `n` — never 0, never the proxy; a new listing of seven sessions
/// is judged on its seven, one of three is not.
#[test]
fn the_average_is_the_mean_of_five_or_more_known_sessions() {
    let mut missing = window(20_000_000.0);
    missing[0] = WindowSession::Missing;
    let reading = us_universe(&missing, Some(5.0e8), LISTED);
    assert_eq!(
        (
            reading.verdict,
            reading.adv_usd,
            reading.known_sessions(),
            reading.missing_sessions
        ),
        (UsVerdict::Member, Some(20_000_000.0), 19, 1)
    );

    // `close × volume` would be a proxy: not this rule's figure, and not 0.
    let mut proxy = window(20_000_000.0);
    proxy[19] = traded(None);
    let reading = us_universe(&proxy, Some(5.0e8), LISTED);
    assert_eq!(
        (
            reading.verdict,
            reading.adv_usd,
            reading.known_sessions(),
            reading.unofficial_sessions
        ),
        (UsVerdict::Member, Some(20_000_000.0), 19, 1)
    );

    // A new listing: the sessions before its first are not received.
    let young = |listed: usize| -> Vec<WindowSession> {
        (0..US_ADV_SESSIONS)
            .map(|index| {
                if index < US_ADV_SESSIONS - listed {
                    WindowSession::Missing
                } else {
                    traded(Some(12_000_000.0))
                }
            })
            .collect()
    };
    let seven = us_universe(&young(7), Some(5.0e8), LISTED);
    assert_eq!(
        (
            seven.verdict,
            seven.adv_usd,
            seven.known_sessions(),
            seven.missing_sessions
        ),
        (UsVerdict::Member, Some(12_000_000.0), 7, 13)
    );
    // A no-trade session is one of them: its 0 is in the mean.
    let mut quiet = young(7);
    quiet[US_ADV_SESSIONS - 1] = WindowSession::NoTrade;
    let reading = us_universe(&quiet, Some(5.0e8), LISTED);
    assert_eq!(
        (reading.verdict, reading.adv_usd, reading.known_sessions()),
        (UsVerdict::Member, Some(6.0 * 12_000_000.0 / 7.0), 7)
    );
    // Three are too few: not ready, and it says how many.
    let three = us_universe(&young(3), Some(5.0e8), LISTED);
    assert_eq!(
        (three.verdict, three.adv_usd, three.known_sessions()),
        (UsVerdict::NotReady, None, 3)
    );
    let why = three.why.as_deref().unwrap();
    assert!(why.starts_with("TURNOVER_HISTORY_SHORT:3 — "), "{why}");
    let five = us_universe(&young(US_ADV_MIN_SESSIONS), Some(5.0e8), LISTED);
    assert_eq!(five.verdict, UsVerdict::Member, "five is enough");

    // A window the caller could not fill is short, and says so.
    let reading = us_universe(&window(50_000_000.0)[..15], Some(5.0e8), LISTED);
    assert_eq!(
        (
            reading.verdict,
            reading.missing_sessions,
            reading.known_sessions()
        ),
        (UsVerdict::Member, 5, 15)
    );

    // A cap not known: not ready, and it says which.
    let reading = us_universe(&window(50_000_000.0), None, LISTED);
    assert_eq!(reading.verdict, UsVerdict::NotReady);
    assert_eq!(reading.why.as_deref(), Some("시총 값 없음"));
    assert_eq!(reading.adv_usd, Some(50_000_000.0));
}

#[test]
fn a_known_failure_outranks_an_unknown_and_the_listing_comes_first() {
    let mut missing = window(50_000_000.0);
    missing[3] = WindowSession::Missing;
    // The cap is known to fail: the unread average does not matter.
    assert_eq!(
        us_universe(&missing, Some(1.0e8), LISTED).verdict,
        UsVerdict::BelowCap
    );
    // The average is known to fail: the unknown cap does not matter.
    assert_eq!(
        us_universe(&window(1_000_000.0), None, LISTED).verdict,
        UsVerdict::BelowAdv
    );
    for venue in [None, Some("ARCA")] {
        let listing = UsListing {
            common_stock: true,
            kis_excd: venue,
        };
        assert_eq!(
            us_universe(&window(50_000_000.0), Some(5.0e8), listing).verdict,
            UsVerdict::UnsupportedExchange
        );
    }
    let fund = UsListing {
        common_stock: false,
        kis_excd: Some("NYS"),
    };
    assert_eq!(
        us_universe(&window(50_000_000.0), Some(5.0e8), fund).verdict,
        UsVerdict::NotCommon
    );
    // A negative or non-finite cap is not a cap.
    assert_eq!(
        us_universe(&window(50_000_000.0), Some(f64::NAN), LISTED).verdict,
        UsVerdict::NotReady
    );
}

#[test]
fn the_window_is_the_exchanges_sessions_ending_at_the_as_of() {
    let nyse = UsRuleCalendar::new(BTreeSet::new(), "golden");
    let days = session_window(&nyse, date("2026-10-02"), US_ADV_SESSIONS).expect("window");
    assert_eq!(days.len(), 20);
    assert_eq!(days.first(), Some(&date("2026-09-04")));
    assert_eq!(days.last(), Some(&date("2026-10-02")));
    // Labor Day and the weekends are not sessions.
    assert!(!days.contains(&date("2026-09-07")));
    assert!(!days.contains(&date("2026-09-26")));
    // Ending on a closed day: the window ends at the session before it.
    let weekend = session_window(&nyse, date("2026-10-04"), 3).expect("window");
    assert_eq!(
        weekend,
        [date("2026-09-30"), date("2026-10-01"), date("2026-10-02")]
    );
}

#[test]
fn every_verdict_has_its_code() {
    let codes: Vec<&str> = [
        UsVerdict::Member,
        UsVerdict::UnsupportedExchange,
        UsVerdict::NotCommon,
        UsVerdict::BelowCap,
        UsVerdict::BelowAdv,
        UsVerdict::NotReady,
    ]
    .iter()
    .map(|verdict| verdict.code())
    .collect();
    assert_eq!(
        codes,
        [
            "MEMBER",
            "UNSUPPORTED_EXCHANGE",
            "NOT_COMMON",
            "BELOW_CAP",
            "BELOW_ADV",
            "NOT_READY"
        ]
    );
    for verdict in [UsVerdict::Member, UsVerdict::BelowAdv] {
        assert_eq!(
            serde_json::to_value(verdict).unwrap(),
            serde_json::json!(verdict.code())
        );
    }
}
