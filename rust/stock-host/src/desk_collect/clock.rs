//! When a desk network axis is due (`stockbot/surface/desk_sections/build.py` `NETWORK_AXES`,
//! `axis_due`; the session gates of `stockbot/app/runtime/idle_policy.py`).
//!
//! An axis is fetched when its last fetch (`observation.fetched_at_utc`) is at least its TTL ago:
//! its base TTL while its market's session is open, and at least
//! [`OFF_SESSION_TTL_SECS`] (30 minutes) while it is closed — the last value stays, only the
//! re-fetch waits. Never fetched (or an unreadable clock) is due.
//!
//! The sessions, as the Python job judges them (no KR holiday table there: the weekday rule):
//! * KR open = a weekday, 08:00 ≤ KST < 15:40 (NXT pre-market through the closing auction —
//!   `KR_ACTIVE_PHASES`).
//! * US open = an NYSE trading day (the rule calendar; unknown = the weekday rule),
//!   04:00 ≤ ET < 20:00 (pre-market through after-hours).

use chrono::{DateTime, Datelike, NaiveDateTime, NaiveTime, Timelike, Utc, Weekday};
use stock_data::calendar::{UsRuleCalendar, local_datetime, market_tz};
use stock_domain::market::MarketId;

use crate::legacy_import::desk_projection::pyv::isoformat_utc;
use crate::legacy_import::py::parse_iso_text;

/// The re-fetch hold of an axis whose market is closed (`live_axes._OFF_SESSION_TTL_SEC`).
pub const OFF_SESSION_TTL_SECS: f64 = 1_800.0;

/// Which session shortens an axis' TTL (`build.py` `AxisRule.market_open`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// Open while either KR or US is open (`us_futures`).
    KrOrUs,
    /// Open while US is open (`us_realtime`).
    Us,
    /// Open while KR is open (`kr_index_live`).
    Kr,
    /// Open while KR is **closed** (`kr_night_live`: the night market works then).
    KrClosed,
    /// Open on UTC weekdays (`fx_live`: FX trades every weekday).
    UtcWeekday,
    /// Always open (`tokenized_markets`, `external_position_consensus`).
    Always,
}

/// One axis' rule: its base TTL and its gate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisRule {
    /// Seconds between fetches while the gate is open.
    pub base_ttl_secs: f64,
    /// The session that shortens it.
    pub gate: Gate,
}

/// Monday to Friday (no holiday table, as the Python jobs judge it).
pub(crate) fn is_weekday(day: Weekday) -> bool {
    !matches!(day, Weekday::Sat | Weekday::Sun)
}

/// `hour:minute:00`.
pub(crate) fn hm(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).unwrap_or(NaiveTime::MIN)
}

/// The KST wall time of an instant.
pub(crate) fn kst(now: DateTime<Utc>) -> NaiveDateTime {
    now.with_timezone(&market_tz(MarketId::Kr)).naive_local()
}

fn ns(now: DateTime<Utc>) -> i64 {
    now.timestamp_nanos_opt().unwrap_or(i64::MAX)
}

/// KR session open at `now` (module doc).
pub fn kr_session_open(now: DateTime<Utc>) -> bool {
    let local = local_datetime(ns(now), market_tz(MarketId::Kr));
    let time = local.time().with_nanosecond(0).unwrap_or(local.time());
    is_weekday(local.weekday()) && time >= hm(8, 0) && time < hm(15, 40)
}

/// US session open at `now` (module doc).
pub fn us_session_open(now: DateTime<Utc>, calendar: Option<&UsRuleCalendar>) -> bool {
    let local = local_datetime(ns(now), market_tz(MarketId::Us));
    let day = local.date_naive();
    let trading = calendar
        .and_then(|calendar| calendar.is_trading_day(day).ok())
        .unwrap_or_else(|| is_weekday(local.weekday()));
    let time = local.time();
    trading && time >= hm(4, 0) && time < hm(20, 0)
}

/// Whether `gate` is open at `now`.
pub fn gate_open(gate: Gate, now: DateTime<Utc>, calendar: Option<&UsRuleCalendar>) -> bool {
    match gate {
        Gate::KrOrUs => kr_session_open(now) || us_session_open(now, calendar),
        Gate::Us => us_session_open(now, calendar),
        Gate::Kr => kr_session_open(now),
        Gate::KrClosed => !kr_session_open(now),
        Gate::UtcWeekday => is_weekday(now.weekday()),
        Gate::Always => true,
    }
}

/// The TTL of `base_ttl_secs` with the market open or not (`live_axes._live_ttl_sec`).
pub fn live_ttl_secs(base_ttl_secs: f64, market_open: bool) -> f64 {
    if market_open {
        base_ttl_secs
    } else {
        base_ttl_secs.max(OFF_SESSION_TTL_SECS)
    }
}

/// Whether an axis of `rule` last fetched at `fetched_at` (ISO-8601) is due at `now`.
pub fn axis_due(
    rule: AxisRule,
    fetched_at: Option<&str>,
    now: DateTime<Utc>,
    calendar: Option<&UsRuleCalendar>,
) -> bool {
    let Some(at) = fetched_at.and_then(parse_iso) else {
        return true;
    };
    let ttl = live_ttl_secs(rule.base_ttl_secs, gate_open(rule.gate, now, calendar));
    #[allow(clippy::cast_precision_loss)]
    let elapsed = (now - at).num_milliseconds() as f64 / 1_000.0;
    elapsed >= ttl
}

/// An ISO-8601 instant as the Python job reads one (`parse_iso_or_none`: a trailing `Z` is UTC, a
/// naive time is UTC).
pub fn parse_iso(text: &str) -> Option<DateTime<Utc>> {
    DateTime::<Utc>::from_timestamp_micros(parse_iso_text(text)?)
}

/// `now` as the Python job writes an instant (`datetime.isoformat()` in UTC: microseconds only
/// when not zero, `+00:00`).
pub fn iso_utc(now: DateTime<Utc>) -> String {
    isoformat_utc(now.timestamp_micros()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        parse_iso(text).expect("an instant")
    }

    /// Module doc: the KR window is 08:00–15:40 KST on weekdays; the US one 04:00–20:00 ET on
    /// NYSE trading days; an axis closed waits 30 minutes, open its own TTL.
    #[test]
    fn the_sessions_and_the_ttl_as_the_python_job_judges_them() {
        // Tuesday 2026-10-13 09:00 KST = 00:00 UTC.
        assert!(kr_session_open(at("2026-10-13T00:00:00+00:00")));
        // 15:40 KST closes.
        assert!(!kr_session_open(at("2026-10-13T06:40:00+00:00")));
        assert!(kr_session_open(at("2026-10-13T06:39:59+00:00")));
        // Saturday.
        assert!(!kr_session_open(at("2026-10-17T01:00:00+00:00")));
        let nyse = UsRuleCalendar::nyse("desk-test").expect("calendar");
        // 2026-10-13 10:00 ET (EDT) = 14:00 UTC.
        assert!(us_session_open(
            at("2026-10-13T14:00:00+00:00"),
            Some(&nyse)
        ));
        // 20:00 ET closes.
        assert!(!us_session_open(
            at("2026-10-14T00:00:00+00:00"),
            Some(&nyse)
        ));
        // Thanksgiving 2026-11-26 is no session.
        assert!(!us_session_open(
            at("2026-11-26T15:00:00+00:00"),
            Some(&nyse)
        ));
        let rule = AxisRule {
            base_ttl_secs: 60.0,
            gate: Gate::Kr,
        };
        let open = at("2026-10-13T01:00:00+00:00");
        assert!(axis_due(rule, None, open, Some(&nyse)));
        assert!(!axis_due(
            rule,
            Some("2026-10-13T00:59:30+00:00"),
            open,
            Some(&nyse)
        ));
        assert!(axis_due(
            rule,
            Some("2026-10-13T00:59:00+00:00"),
            open,
            Some(&nyse)
        ));
        let closed = at("2026-10-13T10:00:00+00:00");
        assert!(!axis_due(
            rule,
            Some("2026-10-13T09:40:00+00:00"),
            closed,
            Some(&nyse)
        ));
        assert!(axis_due(
            rule,
            Some("2026-10-13T09:30:00+00:00"),
            closed,
            Some(&nyse)
        ));
        assert_eq!(iso_utc(open), "2026-10-13T01:00:00+00:00");
        assert_eq!(
            iso_utc(at("2026-10-13T01:00:00.25+00:00")),
            "2026-10-13T01:00:00.250000+00:00"
        );
    }
}
