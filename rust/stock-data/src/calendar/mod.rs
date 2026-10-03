//! Market calendars and sessions (`IMP-20-KERNEL.md` §7).
//!
//! Three questions, one contract: *is this date a trading day*, *which session
//! is live at this instant*, and *how many trading days lie between two dates*.
//! The port keeps the two Python properties that matter most:
//!
//! 1. **No literal `09:00` outside a table.** Every wall-clock boundary is a
//!    named constant in [`session`], assembled into one
//!    [`SessionSchedule`](session::SessionSchedule) per market. DST never
//!    appears as a branch — boundaries are local wall-clock times and
//!    `chrono-tz` resolves the offset per instant, exactly as `zoneinfo` does
//!    for `market_session.py` / `us_session.py`.
//! 2. **Unknown is not closed.** [`TradingDayVerdict::is_open_day`] answers
//!    `Some(true)` / `Some(false)` / `None`, and a `None` propagates as
//!    [`KernelError::CalendarUnknown`] or as `Ok(None)` from the counting
//!    functions. Nothing here converts "the table does not cover this date"
//!    into "the market was shut".
//!
//! Two implementations, because the two markets know their holidays
//! differently:
//!
//! * [`UsRuleCalendar`] computes NYSE holidays and early closes from Rule 7.2
//!   plus the Easter computus, and carries only the ad-hoc closures no rule can
//!   derive;
//! * [`TradingDaySet`] is an injected session table with an explicit validity
//!   range, which is the only honest shape for KR, whose holidays are partly
//!   lunar and are published rather than derived.
//!
//! `SessionState::Halted` is reachable from neither: a halt is an exchange
//! event, not a time of day. A caller that tracks halts overrides the state
//! from its own flag after asking the calendar.

pub mod session;
pub mod trading_days;
pub mod us_rules;

use chrono::{NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use stock_domain::market::MarketId;

use crate::error::KernelError;

pub use session::{
    KR_SCHEDULE, KrSessionPhase, LocalMinute, SessionHours, SessionSchedule, SessionState,
    US_EARLY_CLOSE_SCHEDULE, US_SCHEDULE, UsSessionPhase, is_in_local_window, kr_session_phase,
    local_datetime, local_minute, market_tz, session_complete_minute, session_state_at,
    us_session_phase,
};
pub use trading_days::{
    MAX_CALENDAR_SCAN_DAYS, TradingDaySet, TradingDayVerdict, add_trading_days,
    trading_days_between,
};
pub use us_rules::{
    US_AD_HOC_CLOSURES, UsRuleCalendar, easter_sunday, us_early_close_days, us_market_holidays,
};

/// One open trading day.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TradingDay {
    /// Which market the day belongs to.
    pub market: MarketId,
    /// The day in exchange-local civil time.
    pub date: NaiveDate,
    /// Does the regular session end early on this day (US 13:00 ET)?
    pub early_close: bool,
}

/// Identifier of the calendar data a verdict came from.
///
/// Holiday tables get revised — a newly designated holiday, an announced
/// closure, a corrected early close — so a session verdict is only reproducible
/// alongside the revision that produced it. Anything persisting a verdict
/// stores this next to it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CalendarRevision(pub String);

impl CalendarRevision {
    /// Wraps a revision identifier.
    pub fn new(revision: &str) -> CalendarRevision {
        CalendarRevision(revision.to_string())
    }

    /// The identifier.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for CalendarRevision {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a market calendar answers about an instant.
///
/// Every method is pure: the instant arrives as `at_utc_ns` (nanoseconds since
/// the Unix epoch), never from a clock this crate reads.
pub trait MarketCalendar: TradingDayVerdict {
    /// Which market this calendar describes.
    fn market(&self) -> MarketId;

    /// Dated hours, including special opens/closes. Unknown dates are errors.
    /// Rule calendars retain the canonical schedules; injected tables may override them.
    fn session_hours(&self, date: NaiveDate) -> Result<SessionHours, KernelError> {
        self.is_open_day(date)
            .ok_or_else(|| KernelError::CalendarUnknown(date.to_string()))?;
        let noon = market_tz(self.market())
            .from_local_datetime(&date.and_hms_opt(12, 0, 0).ok_or(KernelError::Overflow)?)
            .single()
            .and_then(|at| at.timestamp_nanos_opt())
            .ok_or(KernelError::Overflow)?;
        let early = self.trading_day(noon)?.is_some_and(|day| day.early_close);
        Ok(SessionHours::standard(self.market(), early))
    }

    /// Session live at `at_utc_ns`.
    ///
    /// `Err(CalendarUnknown)` when the calendar has no verdict for that
    /// exchange-local date — the caller must not read it as `Closed`.
    fn session_state(&self, at_utc_ns: i64) -> Result<SessionState, KernelError>;

    /// The trading day `at_utc_ns` falls on.
    ///
    /// `Ok(None)` = that exchange-local date is closed, for certain.
    /// `Err(CalendarUnknown)` = the calendar does not know. The two are
    /// different facts and are returned differently.
    fn trading_day(&self, at_utc_ns: i64) -> Result<Option<TradingDay>, KernelError>;

    /// Most recent trading day whose regular session has already finished at
    /// `at_utc_ns` — today included once its closing auction has passed
    /// (KR 15:30 KST; US 16:00 ET, or 13:00 ET on an early-close day).
    ///
    /// This is what decides "include today's final bar" versus "yesterday's".
    fn latest_completed_session(&self, at_utc_ns: i64) -> Result<Option<NaiveDate>, KernelError>;

    /// Revision of the calendar data behind these answers.
    fn revision(&self) -> CalendarRevision;
}
