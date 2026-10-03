//! Durable session totals, decoded into a new owner only after validation.
use serde::{Deserialize, Serialize};

use super::*;

const SCHEMA: &str = "session_accumulator.v1";

/// A projection of the accumulator, not a deserializable mutable engine.
/// Calendar facts bind both the latest offered day and the held session:
/// a closed-day print can leave an older session's totals in place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionAccumulatorCheckpoint {
    schema: String,
    market: MarketId,
    source_tf: Timeframe,
    admitted_states: Vec<crate::calendar::SessionState>,
    calendar_revision: String,
    captured_at_ns: i64,
    last_ts_ns: Option<i64>,
    offered: u64,
    day: Option<DayCheckpoint>,
    session: Option<TotalsCheckpoint>,
    excluded: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IntervalCheckpoint {
    start_ns: i64,
    end_ns: i64,
    first_day: NaiveDate,
    last_day: NaiveDate,
}

impl From<SessionInterval> for IntervalCheckpoint {
    fn from(interval: SessionInterval) -> Self {
        Self {
            start_ns: interval.start_ns,
            end_ns: interval.end_ns,
            first_day: interval.first_day,
            last_day: interval.last_day,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DayCheckpoint {
    date: NaiveDate,
    session: Option<IntervalCheckpoint>,
    hours: crate::calendar::SessionHours,
}

impl From<DayFacts> for DayCheckpoint {
    fn from(day: DayFacts) -> Self {
        Self {
            date: day.date,
            session: day.session.map(Into::into),
            hours: day.hours,
        }
    }
}

impl DayCheckpoint {
    fn restore(self, calendar: &dyn MarketCalendar) -> Result<DayFacts, KernelError> {
        let actual = DayFacts::read(calendar, self.date)?;
        if Self::from(actual) != self {
            return Err(invalid(
                "stored interval or dated hours differ from the calendar",
            ));
        }
        Ok(actual)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TotalsCheckpoint {
    day: DayCheckpoint,
    price_scale: u8,
    volume: Qty,
    turnover: Option<Money>,
    admitted: u32,
}

fn invalid(reason: &str) -> KernelError {
    KernelError::InvalidParameter {
        name: "session_checkpoint",
        reason: reason.into(),
    }
}

fn admitted_states() -> Vec<crate::calendar::SessionState> {
    crate::calendar::SessionState::ALL
        .into_iter()
        .filter(|state| SessionPolicy::RegularOnly.admits(*state))
        .collect()
}

impl SessionAccumulatorCheckpoint {
    /// Boundary at which the owner was captured; not a new feed observation.
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }

    /// Last offered start, including bars excluded by the session policy.
    pub const fn last_ts_ns(&self) -> Option<i64> {
        self.last_ts_ns
    }
}

impl SessionAccumulator {
    /// Captures the current totals and ordering witness without offering a
    /// synthetic bar, advancing time or replacing absent turnover with zero.
    /// The supplied calendar must still describe both retained dates exactly.
    pub fn checkpoint(
        &self,
        captured_at_ns: i64,
        calendar: &dyn MarketCalendar,
    ) -> Result<SessionAccumulatorCheckpoint, KernelError> {
        let session = self
            .session
            .map(|held| {
                let day = DayFacts::read(calendar, held.interval.first_day)?;
                if day.session != Some(held.interval) || day.hours != held.hours {
                    return Err(invalid(
                        "held session or phase table differs from the calendar",
                    ));
                }
                Ok(TotalsCheckpoint {
                    day: day.into(),
                    price_scale: held.price_scale,
                    volume: held.volume,
                    turnover: held.turnover,
                    admitted: held.admitted,
                })
            })
            .transpose()?;
        let saved = SessionAccumulatorCheckpoint {
            schema: SCHEMA.into(),
            market: self.market,
            source_tf: self.source_tf,
            admitted_states: admitted_states(),
            calendar_revision: calendar.revision().as_str().to_owned(),
            captured_at_ns,
            last_ts_ns: self.last_ts_ns,
            offered: u64::try_from(self.offered)
                .map_err(|_| invalid("offered count is not portable"))?,
            day: self.day.map(Into::into),
            session,
            excluded: self.excluded,
        };
        Self::restore_checkpoint(
            &saved,
            self.market,
            self.source_tf,
            calendar,
            captured_at_ns,
        )?;
        Ok(saved)
    }

    /// Constructs a new accumulator only after checking the whole projection
    /// against the active market, grid, calendar and capture boundary.
    /// Original clocks and counts are retained. Source completion/coverage and
    /// the enclosing instrument/journal pin remain the caller's contract.
    pub fn restore_checkpoint(
        saved: &SessionAccumulatorCheckpoint,
        market: MarketId,
        source_tf: Timeframe,
        calendar: &dyn MarketCalendar,
        now_ns: i64,
    ) -> Result<Self, KernelError> {
        let mut restored = Self::new(market, source_tf)?;
        if saved.schema != SCHEMA
            || saved.market != market
            || saved.source_tf != source_tf
            || saved.admitted_states != admitted_states()
            || calendar.market() != market
            || saved.calendar_revision.trim().is_empty()
            || saved.calendar_revision != calendar.revision().as_str()
            || saved.captured_at_ns > now_ns
            || saved
                .last_ts_ns
                .is_some_and(|last| last > saved.captured_at_ns)
        {
            return Err(invalid(
                "schema, market, grid, calendar revision or clock mismatch",
            ));
        }
        let offered = usize::try_from(saved.offered)
            .map_err(|_| invalid("offered count exceeds this platform"))?;
        if offered == 0 {
            if saved.last_ts_ns.is_some()
                || saved.day.is_some()
                || saved.session.is_some()
                || saved.excluded != 0
            {
                return Err(invalid("empty owner contains observations or totals"));
            }
            return Ok(restored);
        }
        let last = saved
            .last_ts_ns
            .ok_or_else(|| invalid("missing last offered time"))?;
        let day = saved
            .day
            .ok_or_else(|| invalid("missing last offered day"))?;
        if local_datetime(last, market_tz(market)).date_naive() != day.date {
            return Err(invalid("last offered day does not match its clock"));
        }
        let day = day.restore(calendar)?;
        let session = match saved.session {
            None => {
                if day.session.is_some() || u64::from(saved.excluded) != saved.offered {
                    return Err(invalid("owner without a session has invalid exclusions"));
                }
                None
            }
            Some(total) => {
                let held_day = total.day.restore(calendar)?;
                let interval = held_day
                    .session
                    .ok_or_else(|| invalid("held day is closed"))?;
                if held_day.date > day.date
                    || (day.session.is_some() && day.session != Some(interval))
                    || (day.session.is_none() && (held_day.date >= day.date || saved.excluded == 0))
                    || total.volume.scale() != 0
                    || total.volume.raw() < 0
                    || Fixed::new(0, total.price_scale).is_err()
                    || total
                        .turnover
                        .is_some_and(|value| value.scale() != total.price_scale || value.raw() < 0)
                {
                    return Err(invalid(
                        "held day, units, totals or exclusions are inconsistent",
                    ));
                }
                let counted = u64::from(total.admitted) + u64::from(saved.excluded);
                if counted == 0 || counted > saved.offered {
                    return Err(invalid("session counts exceed offered observations"));
                }
                if total.admitted == 0
                    && (total.volume.raw() != 0
                        || total.turnover != Some(Fixed::new(0, total.price_scale)?))
                {
                    return Err(invalid("session without admissions has nonempty totals"));
                }
                if day.session.is_some() {
                    let admitted_last = interval.start_ns <= last
                        && last < interval.end_ns
                        && SessionPolicy::RegularOnly
                            .admits(day.hours.state_at(local_minute(last, market_tz(market))));
                    if (last < interval.start_ns && total.admitted != 0)
                        || (admitted_last && total.admitted == 0)
                        || (!admitted_last && saved.excluded == 0)
                    {
                        return Err(invalid("last offered phase contradicts session counts"));
                    }
                }
                Some(SessionTotals {
                    interval,
                    hours: held_day.hours,
                    price_scale: total.price_scale,
                    volume: total.volume,
                    turnover: total.turnover,
                    admitted: total.admitted,
                })
            }
        };
        restored.last_ts_ns = Some(last);
        restored.offered = offered;
        restored.day = Some(day);
        restored.session = session;
        restored.excluded = saved.excluded;
        Ok(restored)
    }
}
