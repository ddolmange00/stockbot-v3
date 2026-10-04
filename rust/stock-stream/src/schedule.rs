//! When the collector holds a socket: each market's session window, from that
//! market's calendar, in that market's own time zone.
//!
//! A supervised collector runs for weeks. It opens one market session at a
//! time, binds the pipeline to that session's date, and between sessions it
//! holds no socket at all:
//!
//! | market | window (local, exchange zone) | why |
//! |---|---|---|
//! | KR | continuous open − [`WINDOW_LEAD_MINUTES`] … session complete + [`WINDOW_LAG_MINUTES`] = 08:50–15:40 KST | the book of the pre-open auction, the whole regular session and its 15:30 closing print |
//! | US | regular open − lead … regular close (13:00 on an early-close day) + lag = 09:20–16:10 ET | `SessionPolicy::RegularOnly` admits regular-session prints only |
//!
//! Every boundary is one of `stock_data::calendar::session`'s named minutes,
//! resolved to an instant by `chrono-tz` for that date, so daylight saving
//! moves the US window in Korean time (22:20–05:10 KST in summer, 23:20–06:10
//! in winter) without a single hour of offset written here.
//!
//! The two windows never overlap — KR ends at 15:40 KST, US starts at the
//! earliest at 22:20 KST — which is what lets one KIS websocket session and its
//! one subscription cap serve both markets in turn. [`plan`] still refuses to
//! guess if a configuration ever made them overlap: the window that began
//! first is served and the other is reported.
//!
//! # Unknown is not closed
//!
//! A date the calendar has no verdict for (the injected KR table does not cover
//! it) is neither a session nor a holiday: the collector does not open that
//! market, and [`Plan::unknown`] names the market and date so the collector's
//! health says why.

use chrono::{Days, NaiveDate, TimeZone};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz, session::LocalMinute};
use stock_domain::market::MarketId;

use crate::error::StreamError;

/// Minutes before the continuous/regular open the socket opens.
pub const WINDOW_LEAD_MINUTES: u16 = 10;

/// Minutes after the session-complete boundary the socket stays open, so the
/// closing print and the last second's commit land inside the window.
pub const WINDOW_LAG_MINUTES: u16 = 10;

/// How far ahead [`plan`] looks for the next session.
pub const LOOKAHEAD_DAYS: u64 = 14;

const NS_PER_MINUTE: i64 = 60 * 1_000_000_000;

/// One market session the collector serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    /// Market.
    pub market: MarketId,
    /// Exchange-local trading date.
    pub date: NaiveDate,
    /// Whether the exchange closes early that day.
    pub early_close: bool,
    /// Socket opens, Unix nanoseconds.
    pub start_ns: i64,
    /// Socket closes, Unix nanoseconds.
    pub end_ns: i64,
}

impl Window {
    /// The date as `YYYY-MM-DD`.
    pub fn date_iso(&self) -> String {
        self.date.format("%Y-%m-%d").to_string()
    }

    /// Whether `now_ns` is inside `[start_ns, end_ns)`.
    pub const fn contains(&self, now_ns: i64) -> bool {
        self.start_ns <= now_ns && now_ns < self.end_ns
    }
}

/// A market and date the calendar has no verdict for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownDay {
    /// Market.
    pub market: MarketId,
    /// Exchange-local date.
    pub date: NaiveDate,
}

/// What the collector should be doing at one instant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// The session to serve now, if any.
    pub active: Option<Window>,
    /// The next session to open after `now`, over every market, if one is
    /// known inside [`LOOKAHEAD_DAYS`].
    pub next: Option<Window>,
    /// Another market's session that is also live now. Only a configuration
    /// error produces one; it is reported and not served.
    pub overlapping: Option<Window>,
    /// Today's (or a looked-ahead) date the calendar could not answer for, per
    /// market — the first one met.
    pub unknown: Vec<UnknownDay>,
}

/// The instant a local wall-clock minute of `date` falls on in `market`'s zone.
///
/// # Errors
///
/// [`StreamError::Config`] when the minute does not exist or is ambiguous on
/// that date (a DST transition; no session boundary sits on one).
pub fn local_instant(
    market: MarketId,
    date: NaiveDate,
    minute: LocalMinute,
) -> Result<i64, StreamError> {
    let naive = date
        .and_hms_opt(u32::from(minute.hour()), u32::from(minute.minute()), 0)
        .ok_or_else(|| StreamError::Config {
            field: "session window",
            reason: format!("{date} {minute:?} is not a wall-clock time"),
        })?;
    market_tz(market)
        .from_local_datetime(&naive)
        .single()
        .and_then(|local| local.timestamp_nanos_opt())
        .ok_or_else(|| StreamError::Config {
            field: "session window",
            reason: format!(
                "{date} {:02}:{:02} is ambiguous or absent in {}'s zone",
                minute.hour(),
                minute.minute(),
                market.code()
            ),
        })
}

/// The window of `market` on a trading `date`.
///
/// # Errors
///
/// [`local_instant`]'s.
pub fn window_on(
    market: MarketId,
    date: NaiveDate,
    early_close: bool,
) -> Result<Window, StreamError> {
    window_with_hours(
        market,
        date,
        early_close,
        stock_data::calendar::SessionHours::standard(market, early_close),
    )
}

fn window_with_hours(
    market: MarketId,
    date: NaiveDate,
    early_close: bool,
    hours: stock_data::calendar::SessionHours,
) -> Result<Window, StreamError> {
    hours.validate().map_err(|error| StreamError::Config {
        field: "session hours",
        reason: error.to_string(),
    })?;
    let open = hours.regular_open;
    let complete = hours.session_complete;
    let lead = i64::from(WINDOW_LEAD_MINUTES) * NS_PER_MINUTE;
    let lag = i64::from(WINDOW_LAG_MINUTES) * NS_PER_MINUTE;
    Ok(Window {
        market,
        date,
        early_close,
        start_ns: local_instant(market, date, open)? - lead,
        end_ns: local_instant(market, date, complete)? + lag,
    })
}

/// A market's verdict on one date: open (and whether early), closed, or
/// unknown. Asked at local noon, which no zone transition and no session
/// boundary touches.
pub(crate) fn verdict(
    calendar: &dyn MarketCalendar,
    date: NaiveDate,
) -> Result<Option<Option<bool>>, StreamError> {
    let noon = local_instant(
        calendar.market(),
        date,
        LocalMinute::new(12, 0).map_err(|_| StreamError::Config {
            field: "session window",
            reason: "noon is not a local minute".to_string(),
        })?,
    )?;
    Ok(match calendar.trading_day(noon) {
        Ok(Some(day)) => Some(Some(day.early_close)),
        Ok(None) => Some(None),
        Err(_) => None,
    })
}

/// What to serve at `now_ns` across `calendars` (one per market served).
///
/// A window is active when `now` is inside it. The next window is the
/// earliest one starting after `now` (or active later today) over every
/// market, found by walking each market's dates forward from its local today;
/// the walk of a market stops at the first date its calendar cannot answer,
/// which is reported in [`Plan::unknown`] rather than skipped.
///
/// # Errors
///
/// [`local_instant`]'s.
pub fn plan(now_ns: i64, calendars: &[&dyn MarketCalendar]) -> Result<Plan, StreamError> {
    let mut plan = Plan::default();
    let mut live: Vec<Window> = Vec::new();
    for calendar in calendars {
        let market = calendar.market();
        let today = local_datetime(now_ns, market_tz(market)).date_naive();
        for offset in 0..=LOOKAHEAD_DAYS {
            let Some(date) = today.checked_add_days(Days::new(offset)) else {
                break;
            };
            let Some(open) = verdict(*calendar, date)? else {
                plan.unknown.push(UnknownDay { market, date });
                break;
            };
            let Some(early_close) = open else {
                continue;
            };
            let hours = calendar
                .session_hours(date)
                .map_err(|error| StreamError::Config {
                    field: "session hours",
                    reason: error.to_string(),
                })?;
            let window = window_with_hours(market, date, early_close, hours)?;
            if window.end_ns <= now_ns {
                continue;
            }
            if window.contains(now_ns) {
                live.push(window);
                continue;
            }
            if plan
                .next
                .as_ref()
                .is_none_or(|next| window.start_ns < next.start_ns)
            {
                plan.next = Some(window);
            }
            break;
        }
    }
    live.sort_by_key(|window| (window.start_ns, window.market.code()));
    let mut live = live.into_iter();
    plan.active = live.next();
    plan.overlapping = live.next();
    Ok(plan)
}

/// The two calendars the collector serves, read from the runtime's own boot
/// document (`calendar.kr` — the injected KRX session table — and
/// `calendar.us_revision`), so the collector opens exactly the sessions the
/// runtime trades and no second table exists to disagree with it.
///
/// The document is read, not verified: its digest pins the runtime's
/// composition, and the collector decides nothing but when to hold a socket.
///
/// # Errors
///
/// [`StreamError::Config`] for a document without a well-formed calendar
/// section, or one `stock_data` refuses.
pub fn calendars_from_boot(
    bytes: &[u8],
) -> Result<
    (
        stock_data::calendar::TradingDaySet,
        stock_data::calendar::UsRuleCalendar,
    ),
    StreamError,
> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct KrInput {
        revision: String,
        start: NaiveDate,
        end: NaiveDate,
        open_days: std::collections::BTreeSet<NaiveDate>,
        #[serde(default)]
        session_hours: std::collections::BTreeMap<NaiveDate, stock_data::calendar::SessionHours>,
        /// The days of `session_hours` the boot marks provisional (`[U]`, no
        /// exchange announcement yet): the collector runs their hours as
        /// stated, the marker is the desk's — accepted, not read.
        #[serde(default, rename = "provisional_days")]
        _provisional_days: std::collections::BTreeSet<NaiveDate>,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct CalendarInput {
        kr: KrInput,
        us_revision: String,
    }
    let refused = |reason: String| StreamError::Config {
        field: "--calendar",
        reason,
    };
    let document: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| refused(format!("not a JSON document: {error}")))?;
    let section = document
        .get("calendar")
        .ok_or_else(|| refused("the document has no `calendar` section".to_string()))?;
    let input: CalendarInput = serde_json::from_value(section.clone())
        .map_err(|error| refused(format!("`calendar`: {error}")))?;
    if input.kr.revision.trim().is_empty() || input.us_revision.trim().is_empty() {
        return Err(refused("a calendar revision is blank".to_string()));
    }
    let kr = stock_data::calendar::TradingDaySet::kr(
        input.kr.open_days,
        (input.kr.start, input.kr.end),
        &input.kr.revision,
    )
    .and_then(|calendar| calendar.with_session_hours(input.kr.session_hours))
    .map_err(|error| refused(format!("KR table: {error}")))?;
    let us = stock_data::calendar::UsRuleCalendar::nyse(&input.us_revision)
        .map_err(|error| refused(format!("US rules: {error}")))?;
    Ok((kr, us))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use stock_data::calendar::{TradingDaySet, UsRuleCalendar};

    use super::*;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    fn kst(text: &str) -> i64 {
        let naive =
            chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("date time");
        market_tz(MarketId::Kr)
            .from_local_datetime(&naive)
            .single()
            .and_then(|local| local.timestamp_nanos_opt())
            .expect("instant")
    }

    /// KR 2026-09-24/25 are Chuseok; 09-28 and 09-29 open.
    fn kr() -> TradingDaySet {
        let open: BTreeSet<NaiveDate> = ["2026-09-23", "2026-09-28", "2026-09-29", "2026-09-30"]
            .into_iter()
            .map(date)
            .collect();
        TradingDaySet::kr(open, (date("2026-09-21"), date("2026-09-30")), "test").expect("kr")
    }

    #[test]
    fn dated_open_close_selects_the_actual_collector_window() {
        use stock_data::calendar::SessionHours;
        let mut hours = SessionHours::standard(MarketId::Kr, false);
        hours.open_auction = LocalMinute::new(9, 50).unwrap();
        hours.regular_open = LocalMinute::new(10, 0).unwrap();
        hours.close_auction = LocalMinute::new(16, 20).unwrap();
        hours.session_complete = LocalMinute::new(16, 30).unwrap();
        hours.after_hours = LocalMinute::new(16, 40).unwrap();
        let cal = kr()
            .with_session_hours(std::collections::BTreeMap::from([(
                date("2026-09-23"),
                hours,
            )]))
            .unwrap();
        let calendars: [&dyn MarketCalendar; 1] = [&cal];
        let before = plan(kst("2026-09-23 09:30"), &calendars).unwrap();
        assert!(before.active.is_none());
        assert_eq!(before.next.unwrap().start_ns, kst("2026-09-23 09:50"));
        let actual = plan(kst("2026-09-23 16:00"), &calendars)
            .unwrap()
            .active
            .unwrap();
        assert_eq!(actual.end_ns, kst("2026-09-23 16:40"));
    }

    #[test]
    fn collector_boot_preserves_dated_hours() {
        use stock_data::calendar::SessionHours;
        let mut hours = SessionHours::standard(MarketId::Kr, false);
        hours.regular_open = LocalMinute::new(10, 0).unwrap();
        let boot = serde_json::json!({"calendar": {
            "kr": {"revision": "fixture", "start": "2026-01-01", "end": "2026-01-05",
                "open_days": ["2026-01-02", "2026-01-05"], "session_hours": {"2026-01-02": hours}},
            "us_revision": "fixture"
        }});
        let (kr, _) = calendars_from_boot(&serde_json::to_vec(&boot).unwrap()).unwrap();
        assert_eq!(
            kr.session_hours(date("2026-01-02")).unwrap().regular_open,
            LocalMinute::new(10, 0).unwrap()
        );
    }

    #[test]
    fn the_windows_follow_each_markets_zone_and_calendar() {
        let kr = kr();
        let us = UsRuleCalendar::nyse("test").expect("us");
        let calendars: [&dyn MarketCalendar; 2] = [&kr, &us];

        // Saturday 2026-09-26 14:00 KST: KR closed through the weekend, the
        // next session is Monday's KR at 08:50 KST.
        let idle = plan(kst("2026-09-26 14:00"), &calendars).expect("plan");
        assert_eq!(idle.active, None);
        let next = idle.next.expect("next");
        assert_eq!((next.market, next.date), (MarketId::Kr, date("2026-09-28")));
        assert_eq!(next.start_ns, kst("2026-09-28 08:50"));
        assert_eq!(next.end_ns, kst("2026-09-28 15:40"));

        // Monday 10:00 KST: KR live.
        let live = plan(kst("2026-09-28 10:00"), &calendars).expect("plan");
        assert_eq!(live.active.map(|w| w.market), Some(MarketId::Kr));
        assert_eq!(live.overlapping, None);

        // Monday 23:00 KST = 10:00 EDT: the US session of 09-28 (ET), whose
        // window is 22:20–05:10 KST under daylight saving.
        let us_live = plan(kst("2026-09-28 23:00"), &calendars).expect("plan");
        let window = us_live.active.expect("US live");
        assert_eq!(
            (window.market, window.date),
            (MarketId::Us, date("2026-09-28"))
        );
        assert_eq!(window.start_ns, kst("2026-09-28 22:20"));
        assert_eq!(window.end_ns, kst("2026-09-29 05:10"));

        // Between them: 16:00 KST is idle, the next one is the US session.
        let gap = plan(kst("2026-09-28 16:00"), &calendars).expect("plan");
        assert_eq!(gap.active, None);
        assert_eq!(gap.next.map(|w| w.market), Some(MarketId::Us));
    }

    #[test]
    fn winter_time_moves_the_us_window_an_hour_in_korea() {
        let us = UsRuleCalendar::nyse("test").expect("us");
        // 2026-11-02 is a Monday after the US leaves daylight saving (11-01).
        let window = window_on(MarketId::Us, date("2026-11-02"), false).expect("window");
        assert_eq!(window.start_ns, kst("2026-11-02 23:20"));
        assert_eq!(window.end_ns, kst("2026-11-03 06:10"));
        // Early close: 13:00 ET + 10 min.
        let early = window_on(MarketId::Us, date("2026-11-27"), true).expect("window");
        assert_eq!(early.end_ns, kst("2026-11-28 03:10"));
        assert!(us.is_early_close_day(date("2026-11-27")).expect("verdict"));
    }

    #[test]
    fn a_date_the_table_does_not_cover_is_unknown_not_closed() {
        let kr = kr();
        let calendars: [&dyn MarketCalendar; 1] = [&kr];
        // 2026-10-01 is beyond the table's range.
        let beyond = plan(kst("2026-10-01 10:00"), &calendars).expect("plan");
        assert_eq!(beyond.active, None);
        assert_eq!(beyond.next, None);
        assert_eq!(
            beyond.unknown,
            vec![UnknownDay {
                market: MarketId::Kr,
                date: date("2026-10-01")
            }]
        );
    }
}
