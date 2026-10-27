//! When the collector holds a socket: each market's session window, from that
//! market's calendar, in that market's own time zone.
//!
//! A supervised collector runs for weeks. It opens one market session at a
//! time, binds the pipeline to that session's date, and between sessions it
//! holds no socket at all:
//!
//! | market | window (local, exchange zone) | why |
//! |---|---|---|
//! | KR | continuous open − [`WINDOW_LEAD_MINUTES`] … after-market close + [`WINDOW_LAG_MINUTES`] = 08:50–20:10 KST | the book of the pre-open auction, the whole regular session and its 15:30 closing print, and the KRX after-market to 20:00 for the REST tape (`crate::tape`, "Extended sessions") |
//! | US | pre-market open − lead … after-market close + lag = 03:50–20:10 ET, clamped (below) | the regular session, and the pre- and post-market for the REST tape |
//!
//! `SessionPolicy::RegularOnly` keeps the websocket pipeline's bars the
//! regular session's whatever the window; the extended minutes are the REST
//! tape's (`bars_rest_ext`). Each window also carries its regular session,
//! `regular_open` → `session_complete` with no lead or lag, and inside it its
//! continuous trading, `regular_open` → `close_auction`
//! ([`Window::in_continuous_trading`]): the only minutes in which the
//! collector reads a silent feed as an outage — in the lead, the pre-market,
//! the closing call (KR 15:20–15:30, no prints until its one), the
//! after-market and the lag a quiet tape is the market. Every boundary is one
//! of `stock_data::calendar::session`'s named minutes (the dated
//! `SessionHours`: `regular_open`, `pre_open`, `close_auction`,
//! `session_complete`, `closed`), resolved to an
//! instant by `chrono-tz` for that date, so daylight saving moves the US
//! window in Korean time without a single hour of offset written here.
//!
//! # One window at a time, KR first
//!
//! One KIS websocket session and its one subscription cap serve both markets
//! in turn, so two windows never overlap — and the extended windows would:
//! the US pre-market (04:00 ET) opens while the KR after-market runs, and the
//! US post-market (to 20:00 ET) runs into the next KR morning. A US window is
//! therefore clamped to the KR windows of the KR dates its edges fall on:
//!
//! * its start waits for a KR window that is open then — [`ClampReason::KrWindowEnd`];
//! * its end comes at the start of a KR window that opens before it —
//!   [`ClampReason::NextKrWindow`];
//! * an edge on a KR date the KR calendar cannot answer narrows to the US
//!   regular window's edge (open − lead, close + lag) — [`ClampReason::KrDayUnknown`].
//!
//! In summer that is 20:10–08:50 KST (07:10–19:50 EDT), in winter 20:10–08:50
//! KST (06:10–18:50 EST); before a KR holiday or a weekend the edge is not
//! clamped. Each window states where its market's schedule put it
//! (`planned_start_ns`, `planned_end_ns`) and why an edge moved — the live
//! tape does not cover the minutes outside, which the evening minute
//! backfill writes to `bars_ext` whole. [`plan`] still refuses to guess if a
//! configuration ever made two windows overlap: the window that began first
//! is served and the other is reported.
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

/// Why a window's edge is not where its market's schedule put it (module
/// doc, "One window at a time, KR first").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClampReason {
    /// The start waits for the end of a KR window open then.
    KrWindowEnd,
    /// The end comes at the start of the next KR window.
    NextKrWindow,
    /// The KR calendar cannot answer for the KR date of that edge: the edge is
    /// the US regular window's.
    KrDayUnknown,
}

impl ClampReason {
    /// Contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ClampReason::KrWindowEnd => "KR_WINDOW_END",
            ClampReason::NextKrWindow => "NEXT_KR_WINDOW",
            ClampReason::KrDayUnknown => "KR_DAY_UNKNOWN",
        }
    }
}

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
    /// Where the market's schedule opens the window, before a clamp.
    pub planned_start_ns: i64,
    /// Where the market's schedule closes the window, before a clamp.
    pub planned_end_ns: i64,
    /// Why `start_ns` is later than `planned_start_ns`, when it is.
    pub start_clamp: Option<ClampReason>,
    /// Why `end_ns` is earlier than `planned_end_ns`, when it is.
    pub end_clamp: Option<ClampReason>,
    /// The regular session and its continuous trading open (the calendar's
    /// `regular_open`: KR 09:00 continuous matching, US 09:30), Unix
    /// nanoseconds — no lead.
    pub regular_open_ns: i64,
    /// Continuous trading ends (the calendar's `close_auction`: KR 15:20,
    /// before the closing call; US the close itself, 16:00 or 13:00 on an
    /// early close), Unix nanoseconds — no lag.
    pub continuous_close_ns: i64,
    /// The regular session is complete (the calendar's `session_complete`:
    /// KR 15:30 after the closing print, US 16:00 or 13:00 on an early
    /// close), Unix nanoseconds — no lag.
    pub regular_close_ns: i64,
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

    /// Whether `now_ns` is inside continuous trading,
    /// `[regular_open_ns, continuous_close_ns)` — not the lead, the
    /// pre-market, the closing call, the after-market or the lag the socket
    /// window also spans.
    pub const fn in_continuous_trading(&self, now_ns: i64) -> bool {
        self.regular_open_ns <= now_ns && now_ns < self.continuous_close_ns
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
    let open = match market {
        MarketId::Kr => hours.regular_open,
        MarketId::Us => hours.pre_open,
    };
    let lead = i64::from(WINDOW_LEAD_MINUTES) * NS_PER_MINUTE;
    let lag = i64::from(WINDOW_LAG_MINUTES) * NS_PER_MINUTE;
    let start_ns = local_instant(market, date, open)? - lead;
    let end_ns = local_instant(market, date, hours.closed)? + lag;
    Ok(Window {
        market,
        date,
        early_close,
        start_ns,
        end_ns,
        planned_start_ns: start_ns,
        planned_end_ns: end_ns,
        start_clamp: None,
        end_clamp: None,
        regular_open_ns: local_instant(market, date, hours.regular_open)?,
        continuous_close_ns: local_instant(market, date, hours.close_auction)?,
        regular_close_ns: local_instant(market, date, hours.session_complete)?,
    })
}

/// `window` (a US window) clamped to the KR windows of the KR dates its
/// planned edges fall on (module doc, "One window at a time, KR first").
fn clamp_to_kr(window: Window, kr: &dyn MarketCalendar) -> Result<Window, StreamError> {
    let lead = i64::from(WINDOW_LEAD_MINUTES) * NS_PER_MINUTE;
    let lag = i64::from(WINDOW_LAG_MINUTES) * NS_PER_MINUTE;
    let regular_start = window.regular_open_ns - lead;
    let regular_end = window.regular_close_ns + lag;
    let mut clamped = window;
    for (edge_ns, is_start) in [
        (clamped.planned_start_ns, true),
        (clamped.planned_end_ns, false),
    ] {
        let kr_date = local_datetime(edge_ns, market_tz(MarketId::Kr)).date_naive();
        match verdict(kr, kr_date)? {
            None if is_start => {
                if clamped.start_ns < regular_start {
                    clamped.start_ns = regular_start;
                    clamped.start_clamp = Some(ClampReason::KrDayUnknown);
                }
            }
            None => {
                if clamped.end_ns > regular_end {
                    clamped.end_ns = regular_end;
                    clamped.end_clamp = Some(ClampReason::KrDayUnknown);
                }
            }
            Some(None) => {}
            Some(Some(early_close)) => {
                let kr_hours = kr
                    .session_hours(kr_date)
                    .map_err(|error| StreamError::Config {
                        field: "session hours",
                        reason: error.to_string(),
                    })?;
                let other = window_with_hours(MarketId::Kr, kr_date, early_close, kr_hours)?;
                if other.start_ns <= clamped.start_ns && clamped.start_ns < other.end_ns {
                    clamped.start_ns = other.end_ns;
                    clamped.start_clamp = Some(ClampReason::KrWindowEnd);
                }
                if clamped.start_ns < other.start_ns && other.start_ns < clamped.end_ns {
                    clamped.end_ns = other.start_ns;
                    clamped.end_clamp = Some(ClampReason::NextKrWindow);
                }
            }
        }
    }
    Ok(clamped)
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
    let kr = calendars
        .iter()
        .copied()
        .find(|calendar| calendar.market() == MarketId::Kr);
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
            let window = match (market, kr) {
                (MarketId::Us, Some(kr)) => clamp_to_kr(window, kr)?,
                _ => window,
            };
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

    fn local(market: MarketId, text: &str) -> i64 {
        let naive =
            chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("date time");
        market_tz(market)
            .from_local_datetime(&naive)
            .single()
            .and_then(|local| local.timestamp_nanos_opt())
            .expect("instant")
    }

    fn kst(text: &str) -> i64 {
        local(MarketId::Kr, text)
    }

    fn et(text: &str) -> i64 {
        local(MarketId::Us, text)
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
        // The window runs to the after-market's close (`closed`) + lag.
        assert_eq!(actual.end_ns, kst("2026-09-23 20:10"));
        // The regular session and its continuous trading follow the dated
        // hours too.
        assert_eq!(actual.regular_open_ns, kst("2026-09-23 10:00"));
        assert_eq!(actual.continuous_close_ns, kst("2026-09-23 16:20"));
        assert_eq!(actual.regular_close_ns, kst("2026-09-23 16:30"));
    }

    /// The minutes the collector judges a silent feed in (`crate::collector`):
    /// continuous trading, not the lead, the extended minutes, the KR closing
    /// call or the lag. 2026-10-28 06:58 KST — 17:58 EDT, the US after-market
    /// — is inside the socket window and outside continuous trading.
    #[test]
    fn continuous_trading_leaves_out_the_closing_call_and_the_extended_minutes() {
        let kr_open: BTreeSet<NaiveDate> = [
            "2026-10-26",
            "2026-10-27",
            "2026-10-28",
            "2026-10-29",
            "2026-10-30",
        ]
        .into_iter()
        .map(date)
        .collect();
        let kr = TradingDaySet::kr(kr_open, (date("2026-10-26"), date("2026-10-30")), "test")
            .expect("kr");
        let us = UsRuleCalendar::nyse("test").expect("us");
        let calendars: [&dyn MarketCalendar; 2] = [&kr, &us];

        // US 2026-10-27 (EDT): the socket 07:10–19:50 EDT (20:10–08:50 KST,
        // clamped), continuous trading = the regular session, 09:30–16:00 EDT.
        let us_live = |at: &str| {
            plan(et(at), &calendars)
                .expect("plan")
                .active
                .filter(|w| w.market == MarketId::Us)
                .expect("US live")
        };
        let window = us_live("2026-10-27 17:58");
        assert_eq!(window.date, date("2026-10-27"));
        assert_eq!(window.regular_open_ns, et("2026-10-27 09:30"));
        assert_eq!(window.continuous_close_ns, et("2026-10-27 16:00"));
        assert_eq!(window.regular_close_ns, et("2026-10-27 16:00"));
        for (at, continuous) in [
            ("2026-10-27 08:00", false),
            ("2026-10-27 09:29", false),
            ("2026-10-27 09:30", true),
            ("2026-10-27 15:41", true),
            ("2026-10-27 15:59", true),
            ("2026-10-27 16:00", false),
            ("2026-10-27 17:58", false),
        ] {
            assert_eq!(us_live(at), window, "{at}");
            assert_eq!(window.in_continuous_trading(et(at)), continuous, "{at}");
        }

        // KR 2026-10-27: the socket 08:50–20:10 KST, the regular session
        // 09:00–15:30 (its closing print included), continuous trading
        // 09:00–15:20 — the closing call and the after-market outside.
        let kr_window = plan(kst("2026-10-27 10:00"), &calendars)
            .expect("plan")
            .active
            .expect("KR live");
        assert_eq!(kr_window.market, MarketId::Kr);
        assert_eq!(kr_window.regular_open_ns, kst("2026-10-27 09:00"));
        assert_eq!(kr_window.continuous_close_ns, kst("2026-10-27 15:20"));
        assert_eq!(kr_window.regular_close_ns, kst("2026-10-27 15:30"));
        for (at, continuous) in [
            ("2026-10-27 08:55", false),
            ("2026-10-27 09:00", true),
            ("2026-10-27 10:00", true),
            ("2026-10-27 15:19", true),
            ("2026-10-27 15:20", false),
            ("2026-10-27 15:25", false),
            ("2026-10-27 15:30", false),
            ("2026-10-27 16:30", false),
            ("2026-10-27 20:05", false),
        ] {
            assert!(kr_window.contains(kst(at)), "{at}");
            assert_eq!(kr_window.in_continuous_trading(kst(at)), continuous, "{at}");
        }

        // An early close ends continuous trading at 13:00 ET.
        let early = window_on(MarketId::Us, date("2026-11-27"), true).expect("window");
        assert_eq!(early.continuous_close_ns, et("2026-11-27 13:00"));
        assert_eq!(early.regular_close_ns, et("2026-11-27 13:00"));
        assert!(early.in_continuous_trading(et("2026-11-27 12:59")));
        assert!(!early.in_continuous_trading(et("2026-11-27 13:00")));
        assert!(!early.in_continuous_trading(et("2026-11-27 13:30")));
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
        assert_eq!(next.end_ns, kst("2026-09-28 20:10"));
        assert_eq!((next.start_clamp, next.end_clamp), (None, None));

        // Monday 10:00 and 16:00 KST: KR live (the after-market runs to 20:00).
        for at in ["2026-09-28 10:00", "2026-09-28 16:00", "2026-09-28 20:09"] {
            let live = plan(kst(at), &calendars).expect("plan");
            assert_eq!(live.active.map(|w| w.market), Some(MarketId::Kr), "{at}");
            assert_eq!(live.overlapping, None, "{at}");
        }

        // The US session of 09-28 (ET): planned 03:50–20:10 EDT = 16:50 KST –
        // 09:10 KST, clamped to 20:10 KST (the KR window's end) – 08:50 KST
        // (the next KR window's start), live from 20:10 KST.
        let us_live = plan(kst("2026-09-28 20:10"), &calendars).expect("plan");
        let window = us_live.active.expect("US live");
        assert_eq!(
            (window.market, window.date),
            (MarketId::Us, date("2026-09-28"))
        );
        assert_eq!(window.start_ns, kst("2026-09-28 20:10"));
        assert_eq!(window.end_ns, kst("2026-09-29 08:50"));
        assert_eq!(window.planned_start_ns, kst("2026-09-28 16:50"));
        assert_eq!(window.planned_end_ns, kst("2026-09-29 09:10"));
        assert_eq!(window.start_clamp, Some(ClampReason::KrWindowEnd));
        assert_eq!(window.end_clamp, Some(ClampReason::NextKrWindow));
        assert_eq!(us_live.overlapping, None);

        // While KR runs, the next US window is the clamped one.
        let ahead = plan(kst("2026-09-28 16:00"), &calendars).expect("plan");
        assert_eq!(
            ahead.next.map(|w| (w.market, w.start_ns)),
            Some((MarketId::Us, kst("2026-09-28 20:10")))
        );
    }

    #[test]
    fn a_us_window_is_clamped_only_where_a_kr_window_is() {
        let kr = kr();
        let us = UsRuleCalendar::nyse("test").expect("us");
        let calendars: [&dyn MarketCalendar; 2] = [&kr, &us];
        let us_window = |at: &str| {
            plan(kst(at), &calendars)
                .expect("plan")
                .active
                .filter(|w| w.market == MarketId::Us)
                .expect("US live")
        };
        // 2026-09-23 (Wed): KR open that day, Chuseok (09-24) the next — the
        // start waits for the KR window, the post-market runs to 20:10 EDT.
        let wednesday = us_window("2026-09-23 23:00");
        assert_eq!(wednesday.start_ns, kst("2026-09-23 20:10"));
        assert_eq!(wednesday.start_clamp, Some(ClampReason::KrWindowEnd));
        assert_eq!(wednesday.end_ns, kst("2026-09-24 09:10"));
        assert_eq!(wednesday.end_clamp, None);
        // 2026-09-25 (Fri): KR closed both days — the planned window whole,
        // from the 04:00 EDT pre-market.
        let friday = us_window("2026-09-25 23:00");
        assert_eq!(friday.start_ns, kst("2026-09-25 16:50"));
        assert_eq!(friday.end_ns, kst("2026-09-26 09:10"));
        assert_eq!((friday.start_clamp, friday.end_clamp), (None, None));
        // 2026-09-30 (Wed): its end falls on 10-01, beyond the KR table — the
        // end narrows to the regular close + lag (16:10 EDT = 05:10 KST).
        let edge = us_window("2026-09-30 23:00");
        assert_eq!(edge.start_clamp, Some(ClampReason::KrWindowEnd));
        assert_eq!(edge.end_ns, kst("2026-10-01 05:10"));
        assert_eq!(edge.end_clamp, Some(ClampReason::KrDayUnknown));
    }

    #[test]
    fn winter_time_moves_the_us_window_an_hour_in_korea() {
        let us = UsRuleCalendar::nyse("test").expect("us");
        // 2026-11-02 is a Monday after the US leaves daylight saving (11-01):
        // the planned window 03:50–20:10 EST = 17:50 KST – 10:10 KST.
        let window = window_on(MarketId::Us, date("2026-11-02"), false).expect("window");
        assert_eq!(window.start_ns, kst("2026-11-02 17:50"));
        assert_eq!(window.end_ns, kst("2026-11-03 10:10"));
        // Clamped by the KR windows of 11-02 and 11-03 (both open):
        // 20:10 KST = 06:10 EST to 08:50 KST = 18:50 EST.
        let kr_open: BTreeSet<NaiveDate> =
            ["2026-11-02", "2026-11-03"].into_iter().map(date).collect();
        let kr = TradingDaySet::kr(kr_open, (date("2026-10-26"), date("2026-11-08")), "test")
            .expect("kr");
        let calendars: [&dyn MarketCalendar; 2] = [&kr, &us];
        let live = plan(kst("2026-11-02 23:30"), &calendars)
            .expect("plan")
            .active
            .expect("US live");
        assert_eq!(live.market, MarketId::Us);
        assert_eq!(live.start_ns, kst("2026-11-02 20:10"));
        assert_eq!(live.end_ns, kst("2026-11-03 08:50"));
        // Early close: the after-market's close still bounds the window
        // (20:00 ET + 10 min) — the calendar's `closed`, not the 13:00 close.
        let early = window_on(MarketId::Us, date("2026-11-27"), true).expect("window");
        assert_eq!(early.end_ns, kst("2026-11-28 10:10"));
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
