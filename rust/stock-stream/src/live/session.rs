//! Display sessions: which trading session a minute belongs to, and where
//! each session's prints are fetched from.
//!
//! | market | session | local minutes (bar start) | fetched from |
//! |---|---|---|---|
//! | KR | `PRE` | 08:00–08:49 KST (NXT pre-market) | `UN` 통합 (NXT + KRX) |
//! | KR | `REGULAR` | 09:00–15:30 KST (15:30 = the closing-auction print) | `J` KRX — the runner's and the daily bars' venue |
//! | KR | `AFTER` | 15:31–19:59 KST (NXT after-market, KRX after-hours) | `UN` 통합 |
//! | US | `DAY` | 20:00–03:59 ET (KIS 주간거래, Blue Ocean) — trade date = the next session's | `BAQ`/`BAY`/`BAA` |
//! | US | `PRE` | 04:00–09:29 ET | `NAS`/`NYS`/`AMS` |
//! | US | `REGULAR` | 09:30–16:00 ET (16:00 = the closing-auction print; –13:00 on an early-close day) | `NAS`/`NYS`/`AMS` |
//! | US | `AFTER` | 16:01 (13:01) –19:59 ET | `NAS`/`NYS`/`AMS` |
//!
//! Every boundary but the US day market is a `stock_data::calendar::session`
//! constant, so the regular session here is the runner's regular session to
//! the minute. The KR regular bars come from the KRX division (`J`) — the one
//! the provider minute backfill, the REST tape and the daily bars use — so a
//! regular minute on the chart is the same minute the runner reads; the
//! extended sessions come from the integrated division (`UN`), which carries
//! the NXT prints and KRX's own after-hours prints together (measured
//! 2026-09-28: `UN` volume = `J` + `NX` minute by minute).
//!
//! **Display only.** Nothing here feeds the runner: its tails read `bars` and
//! `bars_rest`, whose writers keep the regular session only
//! (`SessionPolicy::RegularOnly`, the tape's regular-hours filter), and the
//! extended minutes live only in the collector's short-lived view cache
//! (`crate::live::store`) — never in the lake.

use serde::{Deserialize, Serialize};
use stock_data::calendar::session::{
    LocalMinute, SessionHours, US_AFTER_CLOSE, local_minute, market_tz,
};
use stock_domain::market::MarketId;

use crate::hot::UsVenue;

/// A trading session, as the desk shades it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DisplaySession {
    /// US day market (KIS 주간거래), 20:00–04:00 ET.
    Day,
    /// Pre-market: KR NXT 08:00–08:50, US 04:00–09:30 ET.
    Pre,
    /// The regular session — the one the runner trades.
    Regular,
    /// After-market: KR 15:31–20:00, US after the closing-auction minute –20:00 ET.
    After,
}

impl DisplaySession {
    /// Every session, in the order of a trading day.
    pub const ALL: [DisplaySession; 4] = [
        DisplaySession::Day,
        DisplaySession::Pre,
        DisplaySession::Regular,
        DisplaySession::After,
    ];

    /// Contract string (`DAY`, `PRE`, `REGULAR`, `AFTER`).
    pub const fn code(self) -> &'static str {
        match self {
            DisplaySession::Day => "DAY",
            DisplaySession::Pre => "PRE",
            DisplaySession::Regular => "REGULAR",
            DisplaySession::After => "AFTER",
        }
    }

    /// Reads a contract string.
    pub fn parse(code: &str) -> Option<DisplaySession> {
        DisplaySession::ALL
            .into_iter()
            .find(|session| session.code() == code)
    }

    /// Whether this is an extended session (anything but `REGULAR`).
    pub const fn is_extended(self) -> bool {
        !matches!(self, DisplaySession::Regular)
    }

    /// The sessions a market has.
    pub fn of_market(market: MarketId) -> &'static [DisplaySession] {
        match market {
            MarketId::Kr => &[
                DisplaySession::Pre,
                DisplaySession::Regular,
                DisplaySession::After,
            ],
            MarketId::Us => &DisplaySession::ALL,
        }
    }
}

/// The US day market opens where the after-market closes (20:00 ET) and runs
/// past midnight to [`US_PRE_OPEN`] (KIS `HHDFS76950200` `BAQ` answers
/// `stim=200000`, `etim=040000`, measured 2026-09-28).
pub const US_DAY_OPEN: LocalMinute = US_AFTER_CLOSE;

/// The session of a bar that **starts** at `minute` (market-local), or `None`
/// for a minute no session covers (KR 08:50–08:59 call auction, KR 20:00
/// onwards).
pub fn session_of_minute(
    market: MarketId,
    minute: LocalMinute,
    early_close: bool,
) -> Option<DisplaySession> {
    session_of_minute_with_hours(market, minute, SessionHours::standard(market, early_close))
}

/// Classifies a display minute with the same dated regular boundaries as ingestion.
/// Both markets keep the closing-auction minute in the regular session — KR's
/// 15:30 print and US's 16:00:00 cross (13:00:00 on an early-close day), the
/// day's largest US print and part of the daily bar's volume
/// (`docs/research/2026-10-05-volume-basis.md`: KIS `HHDFS76950200` AAPL
/// 2026-10-02 16:00:00 = 7,981,514 shares) — the close-minute rule
/// `stock_data::volume_basis::minute_session` states for lake rows.
pub fn session_of_minute_with_hours(
    market: MarketId,
    minute: LocalMinute,
    hours: SessionHours,
) -> Option<DisplaySession> {
    match market {
        MarketId::Kr => {
            if minute >= hours.pre_open && minute < hours.open_auction {
                Some(DisplaySession::Pre)
            } else if minute >= hours.regular_open && minute <= hours.session_complete {
                Some(DisplaySession::Regular)
            } else if minute > hours.session_complete && minute < hours.closed {
                Some(DisplaySession::After)
            } else {
                None
            }
        }
        MarketId::Us => {
            if minute >= hours.closed || minute < hours.pre_open {
                Some(DisplaySession::Day)
            } else if minute < hours.regular_open {
                Some(DisplaySession::Pre)
            } else if minute <= hours.session_complete {
                // The bar labelled at the close is the closing-auction print.
                Some(DisplaySession::Regular)
            } else {
                // Below US_DAY_OPEN (= US_AFTER_CLOSE) by the first branch.
                Some(DisplaySession::After)
            }
        }
    }
}

/// [`session_of_minute`] of the market-local minute `ts_ns` falls in.
pub fn session_at(market: MarketId, ts_ns: i64, early_close: bool) -> Option<DisplaySession> {
    session_of_minute(market, local_minute(ts_ns, market_tz(market)), early_close)
}

/// The KR minute-chart division (`FID_COND_MRKT_DIV_CODE`) a session's bars
/// are fetched from: `J` (KRX) for the regular session, `UN` (통합) otherwise.
pub const fn kr_division(session: DisplaySession) -> &'static str {
    match session {
        DisplaySession::Regular => "J",
        _ => "UN",
    }
}

/// The US exchange code (`EXCD`) a session's bars are fetched from: the day
/// market's own code (`BAQ`/`BAY`/`BAA`) or the listing's.
pub const fn us_exchange(venue: UsVenue, session: DisplaySession) -> &'static str {
    match session {
        DisplaySession::Day => venue.day_code(),
        _ => venue.realtime_code(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lm(h: u8, m: u8) -> LocalMinute {
        LocalMinute::new(h, m).expect("minute")
    }

    #[test]
    fn kr_minutes_fall_in_their_sessions() {
        let s = |h, m| session_of_minute(MarketId::Kr, lm(h, m), false);
        assert_eq!(s(7, 59), None);
        assert_eq!(s(8, 0), Some(DisplaySession::Pre));
        assert_eq!(s(8, 49), Some(DisplaySession::Pre));
        assert_eq!(s(8, 50), None);
        assert_eq!(s(9, 0), Some(DisplaySession::Regular));
        assert_eq!(s(15, 19), Some(DisplaySession::Regular));
        // The closing-auction print is labelled 15:30 and is regular.
        assert_eq!(s(15, 30), Some(DisplaySession::Regular));
        assert_eq!(s(15, 40), Some(DisplaySession::After));
        assert_eq!(s(19, 59), Some(DisplaySession::After));
        assert_eq!(s(20, 0), None);
    }

    #[test]
    fn us_minutes_fall_in_their_sessions() {
        let s = |h, m, early| session_of_minute(MarketId::Us, lm(h, m), early);
        assert_eq!(s(20, 0, false), Some(DisplaySession::Day));
        assert_eq!(s(3, 59, false), Some(DisplaySession::Day));
        assert_eq!(s(4, 0, false), Some(DisplaySession::Pre));
        assert_eq!(s(9, 29, false), Some(DisplaySession::Pre));
        assert_eq!(s(9, 30, false), Some(DisplaySession::Regular));
        assert_eq!(s(15, 59, false), Some(DisplaySession::Regular));
        // The 16:00:00 closing cross is regular; the after-market starts after it.
        assert_eq!(s(16, 0, false), Some(DisplaySession::Regular));
        assert_eq!(s(16, 1, false), Some(DisplaySession::After));
        assert_eq!(s(13, 0, false), Some(DisplaySession::Regular));
        // Early close: the cross prints at 13:00:00.
        assert_eq!(s(13, 0, true), Some(DisplaySession::Regular));
        assert_eq!(s(13, 1, true), Some(DisplaySession::After));
        assert_eq!(s(19, 59, false), Some(DisplaySession::After));
    }

    #[test]
    fn divisions_follow_the_session() {
        assert_eq!(kr_division(DisplaySession::Regular), "J");
        assert_eq!(kr_division(DisplaySession::Pre), "UN");
        assert_eq!(kr_division(DisplaySession::After), "UN");
        assert_eq!(us_exchange(UsVenue::Nas, DisplaySession::Day), "BAQ");
        assert_eq!(us_exchange(UsVenue::Nys, DisplaySession::Pre), "NYS");
        for session in DisplaySession::ALL {
            assert_eq!(DisplaySession::parse(session.code()), Some(session));
        }
    }
}
