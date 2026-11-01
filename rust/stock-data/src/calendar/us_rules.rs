//! NYSE rule calendar — holidays, observance and early closes, computed.
//!
//! Port of `stockbot/markets/us/calendar/us_calendar.py`. Unlike the KR
//! calendar (lunar holidays → an injected session table, see
//! [`super::trading_days::TradingDaySet`]), the NYSE regular calendar is fully
//! deterministic:
//!
//! * observance = NYSE Rule 7.2 — a fixed-date holiday on Saturday is observed
//!   the preceding Friday, on Sunday the following Monday; the sole Saturday
//!   exception is New Year's Day, which is *not* observed at all;
//! * Good Friday = Western Gregorian Easter (Meeus/Jones/Butcher) minus 2 days;
//! * Juneteenth is an NYSE holiday from [`JUNETEENTH_FIRST_NYSE_YEAR`] on;
//! * early closes (13:00 ET) = Black Friday every year, plus Jul 3 and Dec 24
//!   only when they fall Mon-Thu. Not codified in Rule 7.2 — an empirical rule
//!   pinned against published calendars in `tests/golden_calendar.rs`.
//!
//! What rules cannot know are unannounced full-day closures (mourning days,
//! disasters). Those are data: [`US_AD_HOC_CLOSURES`] carries the two the
//! Python module pins, and a caller may inject its own set.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use chrono::{Datelike, Days, NaiveDate};
use stock_domain::market::MarketId;

use crate::error::KernelError;

use super::session::{SessionState, local_datetime, local_minute, market_tz, session_state_at};
use super::trading_days::TradingDayVerdict;
use super::{CalendarRevision, MarketCalendar, TradingDay};

/// First year Juneteenth was an NYSE holiday. Earlier years are computed
/// without it; this module does not model any other pre-2022 difference.
pub const JUNETEENTH_FIRST_NYSE_YEAR: i32 = 2022;

/// Full-day closures the rules cannot derive, as `(year, month, day)`.
///
/// Both were confirmed by measurement (whole-universe zero-row days), not by
/// assumption. Leaving them out would make every window crossing them look
/// permanently gapped. Pre-2016 ad-hoc closures (e.g. Hurricane Sandy 2012) are
/// deliberately **not** enumerated — a backfill of that span must confirm them
/// the same way before adding them.
pub const US_AD_HOC_CLOSURES: [(i32, u32, u32); 2] = [
    (2018, 12, 5), // National Day of Mourning — George H. W. Bush
    (2025, 1, 9),  // National Day of Mourning — Jimmy Carter
];

/// Calendar days enumerated backwards when resolving the latest completed US
/// session (`us_market_clock.latest_completed_session` default).
///
/// Ten days always contain a trading day: the longest NYSE closure span is a
/// four-day holiday weekend.
pub const US_LATEST_SESSION_LOOKBACK_DAYS: u32 = 10;

const MON: u32 = 0;
const THU: u32 = 3;
const SAT: u32 = 5;
const SUN: u32 = 6;

fn ymd(year: i32, month: u32, day: u32) -> Result<NaiveDate, KernelError> {
    NaiveDate::from_ymd_opt(year, month, day).ok_or_else(|| KernelError::InvalidParameter {
        name: "date",
        reason: format!("{year:04}-{month:02}-{day:02} is not a civil date"),
    })
}

fn shift(date: NaiveDate, days: i64) -> Result<NaiveDate, KernelError> {
    let shifted = if days >= 0 {
        date.checked_add_days(Days::new(days as u64))
    } else {
        date.checked_sub_days(Days::new(days.unsigned_abs()))
    };
    shifted.ok_or_else(|| KernelError::InvalidParameter {
        name: "date",
        reason: format!("{date} shifted by {days} days leaves the representable range"),
    })
}

fn weekday_index(date: NaiveDate) -> u32 {
    date.weekday().num_days_from_monday()
}

/// Western Gregorian Easter Sunday (Meeus/Jones/Butcher computus).
pub fn easter_sunday(year: i32) -> Result<NaiveDate, KernelError> {
    let a = year % 19;
    let (b, c) = (year / 100, year % 100);
    let (d, e) = (b / 4, b % 4);
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let (month, day) = {
        let total = h + l - 7 * m + 114;
        (total / 31, total % 31)
    };
    ymd(year, month as u32, (day + 1) as u32)
}

/// The `n`-th `weekday` (Mon = 0) of `month`, 1-based `n`.
fn nth_weekday(year: i32, month: u32, weekday: u32, n: u32) -> Result<NaiveDate, KernelError> {
    let first = ymd(year, month, 1)?;
    let ahead = (weekday + 7 - weekday_index(first)) % 7;
    shift(first, i64::from(ahead) + 7 * i64::from(n - 1))
}

/// The last `weekday` (Mon = 0) of `month`.
fn last_weekday(year: i32, month: u32, weekday: u32) -> Result<NaiveDate, KernelError> {
    let next_month_first = if month == 12 {
        ymd(year + 1, 1, 1)?
    } else {
        ymd(year, month + 1, 1)?
    };
    let last = shift(next_month_first, -1)?;
    let back = (weekday_index(last) + 7 - weekday) % 7;
    shift(last, -i64::from(back))
}

/// Rule 7.2 observance of a fixed-date holiday.
///
/// `Ok(None)` = not observed at all (the New Year's Saturday carve-out), which
/// is a different fact from "observed on some other day" and must not collapse
/// into one.
fn observed(date: NaiveDate, saturday_observed: bool) -> Result<Option<NaiveDate>, KernelError> {
    match weekday_index(date) {
        SAT if saturday_observed => shift(date, -1).map(Some),
        SAT => Ok(None),
        SUN => shift(date, 1).map(Some),
        _ => Ok(Some(date)),
    }
}

/// Every NYSE full-day holiday of `year`, as **observed** dates.
pub fn us_market_holidays(year: i32) -> Result<BTreeSet<NaiveDate>, KernelError> {
    let mut fixed = vec![
        // New Year's — Saturday NOT observed (Rule 7.2 accounting-period carve-out).
        (ymd(year, 1, 1)?, false),
        (ymd(year, 7, 4)?, true),   // Independence Day
        (ymd(year, 12, 25)?, true), // Christmas
    ];
    if year >= JUNETEENTH_FIRST_NYSE_YEAR {
        fixed.push((ymd(year, 6, 19)?, true)); // Juneteenth
    }

    let mut days = BTreeSet::new();
    for (date, saturday_observed) in fixed {
        if let Some(obs) = observed(date, saturday_observed)? {
            days.insert(obs);
        }
    }
    days.insert(nth_weekday(year, 1, MON, 3)?); // MLK Day
    days.insert(nth_weekday(year, 2, MON, 3)?); // Washington's Birthday
    days.insert(shift(easter_sunday(year)?, -2)?); // Good Friday
    days.insert(last_weekday(year, 5, MON)?); // Memorial Day
    days.insert(nth_weekday(year, 9, MON, 1)?); // Labor Day
    days.insert(nth_weekday(year, 11, THU, 4)?); // Thanksgiving
    Ok(days)
}

/// 13:00-ET early-close trading days of `year`.
///
/// Jul 3 / Dec 24 shorten only Mon-Thu: on Friday the adjacent Saturday holiday
/// is observed *on* them (full closure wins), on Sat/Sun they are not trading
/// days at all, and the surrounding Friday stays a full session.
pub fn us_early_close_days(year: i32) -> Result<BTreeSet<NaiveDate>, KernelError> {
    let mut days = BTreeSet::new();
    days.insert(shift(nth_weekday(year, 11, THU, 4)?, 1)?); // Black Friday
    for (month, day) in [(7u32, 3u32), (12, 24)] {
        let candidate = ymd(year, month, day)?;
        if weekday_index(candidate) <= THU {
            days.insert(candidate);
        }
    }
    Ok(days)
}

/// First year of [`year_days`]' table.
const TABLED_FROM: i32 = 1900;

/// Last year of [`year_days`]' table.
const TABLED_TO: i32 = 2200;

/// A year's holidays and early closes ([`year_days`]).
type YearDays = (BTreeSet<NaiveDate>, BTreeSet<NaiveDate>);

/// `year`'s holidays ([`us_market_holidays`]) and early closes ([`us_early_close_days`]), each
/// computed once per process for the years `TABLED_FROM..=TABLED_TO` — `None` for another year,
/// or one either rule refuses, which the caller then computes as before. The rules are pure
/// functions of the year; every verdict of [`UsRuleCalendar`] recomputed them (DESK-1101 P3-4:
/// a boot's US daily backfill, 1.3 M bars, spent 32 s admitting them, against 9 s for the KR
/// table's 1.4 M).
fn year_days(year: i32) -> Option<&'static YearDays> {
    static TABLE: OnceLock<Vec<Option<YearDays>>> = OnceLock::new();
    if !(TABLED_FROM..=TABLED_TO).contains(&year) {
        return None;
    }
    let table = TABLE.get_or_init(|| {
        (TABLED_FROM..=TABLED_TO)
            .map(|year| {
                Some((
                    us_market_holidays(year).ok()?,
                    us_early_close_days(year).ok()?,
                ))
            })
            .collect()
    });
    table
        .get(usize::try_from(year - TABLED_FROM).ok()?)?
        .as_ref()
}

/// Rule-computed NYSE calendar.
#[derive(Clone, Debug)]
pub struct UsRuleCalendar {
    ad_hoc_closures: BTreeSet<NaiveDate>,
    revision: CalendarRevision,
    lookback_days: u32,
}

impl UsRuleCalendar {
    /// Builds a calendar over an explicit ad-hoc closure set.
    pub fn new(ad_hoc_closures: BTreeSet<NaiveDate>, revision: &str) -> UsRuleCalendar {
        UsRuleCalendar {
            ad_hoc_closures,
            revision: CalendarRevision::new(revision),
            lookback_days: US_LATEST_SESSION_LOOKBACK_DAYS,
        }
    }

    /// Builds a calendar over the published [`US_AD_HOC_CLOSURES`].
    pub fn nyse(revision: &str) -> Result<UsRuleCalendar, KernelError> {
        let mut closures = BTreeSet::new();
        for (year, month, day) in US_AD_HOC_CLOSURES {
            closures.insert(ymd(year, month, day)?);
        }
        Ok(UsRuleCalendar::new(closures, revision))
    }

    /// Overrides the backward enumeration window of
    /// [`MarketCalendar::latest_completed_session`].
    pub fn with_lookback_days(mut self, lookback_days: u32) -> UsRuleCalendar {
        self.lookback_days = lookback_days;
        self
    }

    /// Is `date` an NYSE trading day?
    pub fn is_trading_day(&self, date: NaiveDate) -> Result<bool, KernelError> {
        if weekday_index(date) >= SAT || self.ad_hoc_closures.contains(&date) {
            return Ok(false);
        }
        match year_days(date.year()) {
            Some((holidays, _)) => Ok(!holidays.contains(&date)),
            None => Ok(!us_market_holidays(date.year())?.contains(&date)),
        }
    }

    /// Is `date` a trading day that closes early (13:00 ET)?
    pub fn is_early_close_day(&self, date: NaiveDate) -> Result<bool, KernelError> {
        Ok(self.is_trading_day(date)?
            && match year_days(date.year()) {
                Some((_, early_closes)) => early_closes.contains(&date),
                None => us_early_close_days(date.year())?.contains(&date),
            })
    }

    /// Ascending trading days in `[start, end]`, both ends inclusive.
    ///
    /// `end < start` is an empty range, matching the Python `while cur <= end`
    /// loop; the *counting* contract that refuses an inverted range lives in
    /// [`super::trading_days::trading_days_between`].
    pub fn trading_days_in(
        &self,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<NaiveDate>, KernelError> {
        let mut out = Vec::new();
        let mut cursor = start;
        while cursor <= end {
            if self.is_trading_day(cursor)? {
                out.push(cursor);
            }
            cursor = shift(cursor, 1)?;
        }
        Ok(out)
    }
}

impl TradingDayVerdict for UsRuleCalendar {
    /// Rule-computed, so a representable date always has a verdict. `None` is
    /// reserved for dates whose year arithmetic leaves the representable range
    /// — unknown, never "closed".
    fn is_open_day(&self, date: NaiveDate) -> Option<bool> {
        self.is_trading_day(date).ok()
    }
}

impl MarketCalendar for UsRuleCalendar {
    fn market(&self) -> MarketId {
        MarketId::Us
    }

    fn session_state(&self, at_utc_ns: i64) -> Result<SessionState, KernelError> {
        let date = local_datetime(at_utc_ns, market_tz(MarketId::Us)).date_naive();
        let is_trading_day = self.is_trading_day(date)?;
        let early_close = is_trading_day && self.is_early_close_day(date)?;
        Ok(session_state_at(
            MarketId::Us,
            local_minute(at_utc_ns, market_tz(MarketId::Us)),
            is_trading_day,
            early_close,
        ))
    }

    fn trading_day(&self, at_utc_ns: i64) -> Result<Option<TradingDay>, KernelError> {
        let date = local_datetime(at_utc_ns, market_tz(MarketId::Us)).date_naive();
        if !self.is_trading_day(date)? {
            return Ok(None);
        }
        Ok(Some(TradingDay {
            market: MarketId::Us,
            date,
            early_close: self.is_early_close_day(date)?,
        }))
    }

    /// Enumerates `lookback_days` calendar days back from the ET date of
    /// `at_utc_ns` and takes the newest trading day whose regular close has
    /// passed (16:00 ET, or 13:00 ET on an early-close day).
    fn latest_completed_session(&self, at_utc_ns: i64) -> Result<Option<NaiveDate>, KernelError> {
        let tz = market_tz(MarketId::Us);
        let today = local_datetime(at_utc_ns, tz).date_naive();
        let first = shift(today, -i64::from(self.lookback_days))?;
        let days = self.trading_days_in(first, today)?;
        let local = local_minute(at_utc_ns, tz);

        let mut latest = None;
        for day in days {
            let eligible = if day < today {
                true
            } else {
                let early_close = self.is_early_close_day(day)?;
                super::session::us_schedule(early_close).is_session_complete(local)
            };
            if eligible && Some(day) > latest {
                latest = Some(day);
            }
        }
        Ok(latest)
    }

    fn revision(&self) -> CalendarRevision {
        self.revision.clone()
    }
}
