//! The trading-day axis, and the injected-session-table calendar (KR).
//!
//! Two ports live here.
//!
//! **The axis.** Scenario TTLs, holding limits and time-stops are counted in
//! *trading days*, never in calendar time: a scenario filed on Friday must not
//! spend the weekend as lifetime, and a week with a holiday must not expire one
//! before it has seen a session. [`trading_days_between`] and
//! [`add_trading_days`] are that axis, ported from the identical KR/US pair
//! (`kr_calendar.py:132-197`, `us_calendar.py:198-249`) into one implementation
//! parameterised by [`TradingDayVerdict`] — the market argument the Python
//! functions validate exists only because they are two copies of one rule.
//!
//! **The KR calendar.** KR holidays are partly lunar, so no rule computes them;
//! the Python side reads the `exchange_calendars` XKRX session table. Rust
//! takes the same facts as data: [`TradingDaySet`] is a session table injected
//! by the caller with an explicit validity range, and a date outside that range
//! is `Unknown` — never folded into "closed". Folding unknown into closed is
//! what makes a missing bar invisible forever.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Days, NaiveDate};
use stock_domain::market::MarketId;

use crate::error::KernelError;

use super::session::{SessionState, local_datetime, local_minute, market_tz, session_state_at};
use super::{CalendarRevision, MarketCalendar, SessionHours, TradingDay};

/// Calendar-day scan ceiling for [`add_trading_days`].
///
/// The longest KR holiday run does not reach a week, so 400 calendar days cover
/// any realistic 60-trading-day span. The ceiling exists for the other case: a
/// walk that runs off the end of the injected table would otherwise never
/// terminate. Reaching it yields `None` — unknown, not a fabricated date.
pub const MAX_CALENDAR_SCAN_DAYS: u32 = 400;

/// KR closures the packaged XKRX table (exchange_calendars 4.13.2) calls open
/// days. The same set as `stockbot.markets.kr.calendar.kr_calendar`
/// `KR_AD_HOC_CLOSURES`, whose comment carries the full citations.
///
/// * `20260603` (the 9th local elections) and `20260717` (제헌절, a public
///   holiday from 2026): **measured** — no instrument traded (three
///   independent zero-row measurements) — and announced by KRX's release of
///   2026-05-20.
/// * `20270503` (노동절) and `20270719` (제헌절): **stated in advance**, not
///   measured and not KRX's own 2027 list (due in December 2026). Both
///   holidays fall on a Saturday in 2027, and both are 관공서 공휴일 with a
///   Monday 대체공휴일 (우주항공청 「2027년 월력요항」, 2026-06-29); KRX closes on
///   every such 공휴일 (유가증권시장 업무규정 제5조).
///
/// Remove an entry once the packaged table carries it.
pub const KR_AD_HOC_CLOSURES: [(i32, u32, u32); 4] =
    [(2026, 6, 3), (2026, 7, 17), (2027, 5, 3), (2027, 7, 19)];

/// Open-day verdict for one date.
///
/// Three answers, and the third is load-bearing: `Some(true)` open,
/// `Some(false)` closed **for certain**, `None` unknown. A consumer that
/// receives `None` must abandon the whole computation rather than count the day
/// either way.
pub trait TradingDayVerdict {
    /// Is `date` an open day on this calendar?
    fn is_open_day(&self, date: NaiveDate) -> Option<bool>;
}

/// Trading days **after** `start` up to and including `end`.
///
/// Contract, identical to the Python pair:
///
/// * `start` is not counted — entry day is zero trading days held; the next
///   trading day is one;
/// * `end` is counted when it is a trading day (half-open `(start, end]`);
/// * `end == start` → `Ok(Some(0))`;
/// * one unknown day → `Ok(None)` for the whole span. A partial count is not a
///   fact, and degrading it to `0` would keep a holding limit from ever firing;
/// * `end < start` → [`KernelError::InvalidParameter`]. A position cannot be
///   held before it is opened; a reversed clock is a defect, not an input.
pub fn trading_days_between(
    calendar: &dyn TradingDayVerdict,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Option<u32>, KernelError> {
    if end < start {
        return Err(KernelError::InvalidParameter {
            name: "end",
            reason: format!("end {end} precedes start {start}"),
        });
    }
    let mut count = 0;
    let mut cursor = next_day(start)?;
    while cursor <= end {
        match calendar.is_open_day(cursor) {
            None => return Ok(None),
            Some(true) => count += 1,
            Some(false) => {}
        }
        cursor = next_day(cursor)?;
    }
    Ok(Some(count))
}

/// The date `days` trading days after `start`.
///
/// Inverse of [`trading_days_between`]: `trading_days_between(cal, s,
/// add_trading_days(cal, s, n)?) == Some(n)`. `days == 0` returns `start`
/// unchanged. An unknown day, or a walk past [`MAX_CALENDAR_SCAN_DAYS`]
/// calendar days, returns `None`.
pub fn add_trading_days(
    calendar: &dyn TradingDayVerdict,
    start: NaiveDate,
    days: u32,
) -> Result<Option<NaiveDate>, KernelError> {
    if days == 0 {
        return Ok(Some(start));
    }
    let mut remaining = days;
    let mut cursor = start;
    for _ in 0..MAX_CALENDAR_SCAN_DAYS {
        cursor = next_day(cursor)?;
        match calendar.is_open_day(cursor) {
            None => return Ok(None),
            Some(true) => {
                remaining -= 1;
                if remaining == 0 {
                    return Ok(Some(cursor));
                }
            }
            Some(false) => {}
        }
    }
    Ok(None)
}

fn next_day(date: NaiveDate) -> Result<NaiveDate, KernelError> {
    date.checked_add_days(Days::new(1))
        .ok_or_else(|| KernelError::InvalidParameter {
            name: "date",
            reason: format!("{date} + 1 day leaves the representable range"),
        })
}

/// A calendar backed by an injected session table (KR, and any market whose
/// holidays are data rather than rules).
///
/// `range` is the table's validity domain and is enforced, not assumed: asking
/// about a date outside it is [`KernelError::CalendarUnknown`], because an
/// empty answer from a table that never covered the date looks exactly like a
/// holiday and is not one.
#[derive(Clone, Debug)]
pub struct TradingDaySet {
    market: MarketId,
    open_days: BTreeSet<NaiveDate>,
    early_close_days: BTreeSet<NaiveDate>,
    ad_hoc_closures: BTreeSet<NaiveDate>,
    range_start: NaiveDate,
    range_end: NaiveDate,
    revision: CalendarRevision,
    session_hours: BTreeMap<NaiveDate, SessionHours>,
}

impl TradingDaySet {
    /// Builds a session table.
    ///
    /// `ad_hoc_closures` overrides `open_days`: a date in both is closed. An
    /// inverted `range`, or an open day outside it, is refused — a table that
    /// claims less than it holds would answer `Unknown` for days it knows.
    pub fn new(
        market: MarketId,
        open_days: BTreeSet<NaiveDate>,
        early_close_days: BTreeSet<NaiveDate>,
        ad_hoc_closures: BTreeSet<NaiveDate>,
        range: (NaiveDate, NaiveDate),
        revision: &str,
    ) -> Result<TradingDaySet, KernelError> {
        let (range_start, range_end) = range;
        if range_end < range_start {
            return Err(KernelError::InvalidParameter {
                name: "range",
                reason: format!("range end {range_end} precedes start {range_start}"),
            });
        }
        if let Some(stray) = open_days
            .iter()
            .find(|day| **day < range_start || **day > range_end)
        {
            return Err(KernelError::InvalidParameter {
                name: "open_days",
                reason: format!("{stray} lies outside the declared range"),
            });
        }
        Ok(TradingDaySet {
            market,
            open_days,
            early_close_days,
            ad_hoc_closures,
            range_start,
            range_end,
            revision: CalendarRevision::new(revision),
            session_hours: BTreeMap::new(),
        })
    }

    /// KR session table over the published [`KR_AD_HOC_CLOSURES`].
    pub fn kr(
        open_days: BTreeSet<NaiveDate>,
        range: (NaiveDate, NaiveDate),
        revision: &str,
    ) -> Result<TradingDaySet, KernelError> {
        TradingDaySet::new(
            MarketId::Kr,
            open_days,
            BTreeSet::new(),
            kr_ad_hoc_closures()?,
            range,
            revision,
        )
    }

    /// Installs explicit dated hours, refusing closed or unknown dates and malformed phases.
    pub fn with_session_hours(
        mut self,
        hours: BTreeMap<NaiveDate, SessionHours>,
    ) -> Result<Self, KernelError> {
        for (date, supplied) in &hours {
            if !self.verdict(*date)? {
                return Err(KernelError::InvalidParameter {
                    name: "session_hours",
                    reason: format!("{date} has no trading session"),
                });
            }
            supplied.validate()?;
        }
        self.session_hours = hours;
        Ok(self)
    }

    /// Which market this table describes.
    pub fn market(&self) -> MarketId {
        self.market
    }

    /// The table's validity domain, both ends inclusive.
    pub fn range(&self) -> (NaiveDate, NaiveDate) {
        (self.range_start, self.range_end)
    }

    /// Does `date` close early? Outside the range this is `false`, and the
    /// range check belongs to the open-day verdict that always precedes it.
    pub fn is_early_close_day(&self, date: NaiveDate) -> bool {
        self.early_close_days.contains(&date)
    }

    fn covers(&self, date: NaiveDate) -> bool {
        self.range_start <= date && date <= self.range_end
    }

    fn verdict(&self, date: NaiveDate) -> Result<bool, KernelError> {
        self.is_open_day(date)
            .ok_or_else(|| KernelError::CalendarUnknown(date.to_string()))
    }
}

/// The published KR ad-hoc closures as dates.
pub fn kr_ad_hoc_closures() -> Result<BTreeSet<NaiveDate>, KernelError> {
    let mut out = BTreeSet::new();
    for (year, month, day) in KR_AD_HOC_CLOSURES {
        let date = NaiveDate::from_ymd_opt(year, month, day).ok_or_else(|| {
            KernelError::InvalidParameter {
                name: "KR_AD_HOC_CLOSURES",
                reason: format!("{year:04}-{month:02}-{day:02} is not a civil date"),
            }
        })?;
        out.insert(date);
    }
    Ok(out)
}

impl TradingDayVerdict for TradingDaySet {
    fn is_open_day(&self, date: NaiveDate) -> Option<bool> {
        if !self.covers(date) {
            return None;
        }
        if self.ad_hoc_closures.contains(&date) {
            return Some(false);
        }
        Some(self.open_days.contains(&date))
    }
}

impl MarketCalendar for TradingDaySet {
    fn market(&self) -> MarketId {
        self.market
    }

    fn session_hours(&self, date: NaiveDate) -> Result<SessionHours, KernelError> {
        self.verdict(date)?;
        Ok(self
            .session_hours
            .get(&date)
            .copied()
            .unwrap_or_else(|| SessionHours::standard(self.market, self.is_early_close_day(date))))
    }

    fn session_state(&self, at_utc_ns: i64) -> Result<SessionState, KernelError> {
        let tz = market_tz(self.market);
        let date = local_datetime(at_utc_ns, tz).date_naive();
        let is_trading_day = self.verdict(date)?;
        if let Some(hours) = self.session_hours.get(&date) {
            return Ok(if is_trading_day {
                hours.state_at(local_minute(at_utc_ns, tz))
            } else {
                SessionState::Closed
            });
        }
        Ok(session_state_at(
            self.market,
            local_minute(at_utc_ns, tz),
            is_trading_day,
            is_trading_day && self.is_early_close_day(date),
        ))
    }

    fn trading_day(&self, at_utc_ns: i64) -> Result<Option<TradingDay>, KernelError> {
        let tz = market_tz(self.market);
        let date = local_datetime(at_utc_ns, tz).date_naive();
        if !self.verdict(date)? {
            return Ok(None);
        }
        Ok(Some(TradingDay {
            market: self.market,
            date,
            early_close: self.is_early_close_day(date),
        }))
    }

    /// The newest open day in the table that is already finished: any day
    /// before today, or today itself once its closing auction has passed.
    ///
    /// The whole injected table is searched (not a fixed lookback), matching
    /// `market_session.latest_completed_session`, so a long closure still
    /// resolves to the session before it.
    fn latest_completed_session(&self, at_utc_ns: i64) -> Result<Option<NaiveDate>, KernelError> {
        let tz = market_tz(self.market);
        let today = local_datetime(at_utc_ns, tz).date_naive();
        let local = local_minute(at_utc_ns, tz);
        let today_complete = local
            >= self.session_hours.get(&today).map_or_else(
                || {
                    super::session::session_complete_minute(
                        self.market,
                        self.is_early_close_day(today),
                    )
                },
                |hours| hours.session_complete,
            );

        for day in self.open_days.iter().rev() {
            if self.is_open_day(*day) != Some(true) {
                continue; // an ad-hoc closure the table still lists as open
            }
            if *day < today || (*day == today && today_complete) {
                return Ok(Some(*day));
            }
        }
        Ok(None)
    }

    fn revision(&self) -> CalendarRevision {
        self.revision.clone()
    }
}
