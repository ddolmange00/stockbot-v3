//! Dates and instants the way the analysis datasets and the Python rules write them.

use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;

use crate::error::{Result, invalid};

const NS_PER_SECOND: i64 = 1_000_000_000;

/// The market's exchange time zone (`KR` Seoul, `US` New York).
pub fn market_tz(market: &str) -> Result<Tz> {
    match market {
        "KR" => Ok(chrono_tz::Asia::Seoul),
        "US" => Ok(chrono_tz::America::New_York),
        other => Err(invalid(format!("unsupported market {other:?}"))),
    }
}

/// `Date32` of a calendar date.
pub fn date32(date: NaiveDate) -> i32 {
    date.num_days_from_ce()
        - NaiveDate::from_ymd_opt(1970, 1, 1).map_or(0, |d| d.num_days_from_ce())
}

/// Calendar date of a `Date32`.
pub fn date_of(days: i32) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(1970, 1, 1)
        .and_then(|epoch| epoch.checked_add_signed(chrono::Duration::days(i64::from(days))))
}

/// `YYYY-MM-DD` of a `Date32`.
pub fn date_label(days: i32) -> String {
    date_of(days).map_or_else(
        || format!("day{days}"),
        |d| d.format("%Y-%m-%d").to_string(),
    )
}

/// `Date32` of `YYYY-MM-DD`.
pub fn parse_date(text: &str) -> Result<i32> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map(date32)
        .map_err(|_| invalid(format!("date {text:?} is not YYYY-MM-DD")))
}

/// The market-local calendar date of a bar label (its session open instant, UTC ns).
pub fn session_date(tz: Tz, ts_ns: i64) -> Option<NaiveDate> {
    let utc = DateTime::<Utc>::from_timestamp(ts_ns.div_euclid(NS_PER_SECOND), 0)?;
    Some(tz.from_utc_datetime(&utc.naive_utc()).date_naive())
}

/// Python `datetime.isoformat()` of a UTC instant with `+00:00` written `Z` — the stamp
/// `metric_evaluations._utc` produces (microseconds only when non-zero), so stamps compare
/// as strings exactly as the Python rule compares them.
pub fn iso_utc(ns: i64) -> String {
    let secs = ns.div_euclid(NS_PER_SECOND);
    let micros = ns.rem_euclid(NS_PER_SECOND) / 1_000;
    let Some(at) = DateTime::<Utc>::from_timestamp(secs, 0) else {
        return format!("@{ns}");
    };
    let base = at.format("%Y-%m-%dT%H:%M:%S").to_string();
    if micros == 0 {
        format!("{base}Z")
    } else {
        format!("{base}.{micros:06}Z")
    }
}

/// UTC ns of midnight starting `day` in `tz` — a filing known only by its date is taken as
/// known from that market day's start (never the evening before).
pub fn day_start_ns(tz: Tz, day: i32) -> Option<i64> {
    let date = date_of(day)?;
    let local = tz
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()?;
    local.timestamp_nanos_opt()
}

/// `YYYY-MM` of a `Date32` (the month partition label).
pub fn month_label(days: i32) -> String {
    date_of(days).map_or_else(
        || "0000-00".to_string(),
        |d| format!("{:04}-{:02}", d.year(), d.month()),
    )
}
