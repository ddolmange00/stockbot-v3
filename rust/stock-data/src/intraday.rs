//! Regular-session intraday accumulation: session volume and turnover, the
//! session-time clock and the RVOL pace (S-4b, `WAVE4_CONTRACT` C3, C7, C12,
//! C17).
//!
//! One notion of "the session" runs through the module: the calendar-bounded
//! `D1` interval of an exchange-local trading date ([`session_interval`]) —
//! regular open to session completion, early close included. KR 09:00-15:30
//! KST and US 09:30-16:00 ET are both 390 minutes, the basis the legacy pace
//! divides by (`stockbot/markets/kr/feed/kis_indicator_feed.py:79-84`,
//! `stockbot/strategies/signals/specialists/intraday_signals.py:66-78`); a US
//! early close (13:00 ET) makes a 210-minute session.
//!
//! * [`SessionAccumulator`] sums what continuous matching printed in the
//!   session. A bar is admitted when [`SessionPolicy::RegularOnly`] admits its
//!   state and it lies inside the interval — the rule
//!   [`crate::resample::resample_sessions`] builds a `D1` bar from, so a
//!   finished session's volume equals that bar's. Auction, pre-/after-hours
//!   and closed-day prints are counted, never added. The turnover is the exact
//!   sum of the bars' traded value (C3), where the legacy X-1 gate approximated
//!   it as `price × acml_vol` (`stockbot/entry/watch/entry_confirm.py:270-284`).
//! * [`session_elapsed_ns`] is session time: the part of `[from, to)` inside
//!   sessions. It is the C12 capability-age clock — a night, a weekend or a
//!   holiday adds nothing, an early close adds its short session, and a DST
//!   change only moves the UTC instants of the local boundaries.
//! * [`session_elapsed_fraction`], [`rvol_pace`] and [`rvol_band`] are the
//!   legacy RVOL pace and its cold-start bands, made exact.
//!
//! Pure: every instant is an argument — the view's `decision_at_ns` (C17), never
//! a wall clock — and every value is an integer computed exactly; the one
//! rounding (the RVOL at [`RVOL_SCALE`]) is stated where it happens.
//!
//! **Pairing rule.** A pace is only meaningful for totals and a fraction of the
//! *same* session. The accumulator moves to a new session on the first bar of
//! the new trading day; until that bar arrives it still holds the previous
//! session. A caller pairs [`SessionAccumulator::session_start_ns`] with
//! [`SessionFraction::session_start_ns`] and treats a mismatch as "no admitted
//! volume in the fraction's session yet", never as the old session's volume
//! over the new session's clock.

use std::cmp::Ordering;

use chrono::{Days, NaiveDate};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Qty};

use crate::bar::Bar;
use crate::calendar::MarketCalendar;
use crate::calendar::session::{local_datetime, local_minute, market_tz};
use crate::error::KernelError;
use crate::resample::{SessionInterval, SessionPolicy, session_interval};

mod checkpoint;
pub use checkpoint::SessionAccumulatorCheckpoint;

/// Basis points per unit (`10 000 bp = 100 %`).
const BP_PER_UNIT: i64 = 10_000;

/// Floor on the elapsed fraction a pace divides by: 500 bp = 0.05
/// (`intraday_signals.py:78`, `kis_indicator_feed.py:84`). Just after the open
/// a trickle of volume must not explode into a huge pace, so the divisor is at
/// least 5 % of a session (19.5 minutes of a 390-minute one).
pub const ELAPSED_FRACTION_FLOOR_BP: i64 = 500;

/// Decimal scale of an RVOL reading ([`rvol_pace`], [`RvolBands`]).
pub const RVOL_SCALE: u8 = 4;

/// Cold-start RVOL bands `[U]`: CONFIRMED `>= 1.5`, SOFT_ZONE `>= 1.2`
/// (`stockbot/entry/activation/rvol_band.py:100-104` — the fallbacks the legacy
/// classifier ran on while its percentile pool was empty, above the 1.2 / 1.0
/// floors). The adaptive p65/p45 pool needs durable, replay-pinned state and is
/// not part of S-4b (C7).
pub const RVOL_BANDS_COLD_START: RvolBands = RvolBands {
    high: fixed_const(15, 1),
    low: fixed_const(12, 1),
};

// ── session accumulation ──────────────────────────────────────────────────────

/// What [`SessionAccumulator::push`] did with a bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionAdmission {
    /// Printed in continuous matching of its session: added to the totals.
    Admitted,
    /// Printed outside continuous matching — an auction, pre-/after-hours or a
    /// closed day: counted in [`SessionAccumulator::excluded`], not added.
    Excluded,
}

/// Calendar facts of one exchange-local date. Bars arrive in time order, so
/// their dates never decrease and one cached date is enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DayFacts {
    date: NaiveDate,
    /// The date's session; `None` on a closed day.
    session: Option<SessionInterval>,
    hours: crate::calendar::SessionHours,
}

impl DayFacts {
    /// Reads the date's session from `calendar`. A date the calendar does not
    /// know is [`KernelError::CalendarUnknown`], never a closed day.
    fn read(calendar: &dyn MarketCalendar, date: NaiveDate) -> Result<DayFacts, KernelError> {
        let session = session_interval(Timeframe::D1, calendar, date)?;
        let hours = calendar.session_hours(date)?;
        Ok(DayFacts {
            date,
            session,
            hours,
        })
    }
}

/// The held session and what continuous matching printed in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SessionTotals {
    interval: SessionInterval,
    /// Original phase table, retained even when later closed-day bars move
    /// the cached day forward. Checkpoint capture must not rebind old totals
    /// to changed continuous-matching hours under the same interval.
    hours: crate::calendar::SessionHours,
    /// Price scale of the session's bars; a bar's turnover shares it
    /// (`bars.v1` has no turnover scale column).
    price_scale: u8,
    volume: Qty,
    /// `None` once an admitted bar reported no turnover.
    turnover: Option<Money>,
    admitted: u32,
}

impl SessionTotals {
    fn open(
        interval: SessionInterval,
        hours: crate::calendar::SessionHours,
        price_scale: u8,
    ) -> Result<SessionTotals, KernelError> {
        Ok(SessionTotals {
            interval,
            hours,
            price_scale,
            volume: Fixed::new(0, 0)?,
            turnover: Some(Fixed::new(0, price_scale)?),
            admitted: 0,
        })
    }

    /// The totals with `bar` added. Absent turnover stays absent for the rest
    /// of the session: a partial sum would understate the session and read as
    /// a real number downstream.
    fn admit(self, bar: &Bar) -> Result<SessionTotals, KernelError> {
        let volume = self
            .volume
            .raw()
            .checked_add(bar.volume())
            .ok_or(KernelError::Overflow)?;
        let turnover = match (self.turnover, bar.turnover()) {
            (Some(total), Some(add)) => Some(Fixed::new(
                total.raw().checked_add(add).ok_or(KernelError::Overflow)?,
                self.price_scale,
            )?),
            _ => None,
        };
        Ok(SessionTotals {
            volume: Fixed::new(volume, 0)?,
            turnover,
            admitted: self.admitted.checked_add(1).ok_or(KernelError::Overflow)?,
            ..self
        })
    }
}

/// Running totals of one instrument's regular session, fed `S1` or `M1` bars
/// in strictly increasing time.
///
/// A bar belongs to the session of its exchange-local date. The first bar of a
/// later trading day — a pre-market print included — opens that day's session
/// with empty totals, so pre-open readers see zero admitted volume rather than
/// the previous session's. A bar on a closed day belongs to no session: it is
/// counted as excluded and leaves the held session as it was.
///
/// A refused bar (out of order, a mixed scale, a day the calendar does not
/// know, an overflow) leaves the accumulator exactly as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionAccumulator {
    market: MarketId,
    source_tf: Timeframe,
    /// Newest bar offered, admitted or not — the ordering witness.
    last_ts_ns: Option<i64>,
    /// Bars offered since construction: the stream position an ordering error
    /// names.
    offered: usize,
    day: Option<DayFacts>,
    session: Option<SessionTotals>,
    /// Bars not admitted since the held session opened (since construction
    /// while none is held).
    excluded: u32,
}

impl SessionAccumulator {
    /// An empty accumulator for `market`'s `S1` or `M1` bars. Any other
    /// timeframe is refused: a wider bar could straddle a session boundary and
    /// would be classified by its start alone.
    pub fn new(market: MarketId, source_tf: Timeframe) -> Result<SessionAccumulator, KernelError> {
        if !matches!(source_tf, Timeframe::S1 | Timeframe::M1) {
            return Err(KernelError::InvalidParameter {
                name: "source_tf",
                reason: format!("only S1 and M1 bars accumulate into a session, got {source_tf}"),
            });
        }
        Ok(SessionAccumulator {
            market,
            source_tf,
            last_ts_ns: None,
            offered: 0,
            day: None,
            session: None,
            excluded: 0,
        })
    }

    /// Offers the next bar.
    ///
    /// The bar is admitted when its session state (by the local minute of its
    /// start, as [`crate::resample`] classifies bars) is continuous matching
    /// and it lies inside its date's session interval; otherwise it is counted
    /// as excluded. Refusals: a calendar of another market (`calendar`), a bar
    /// not after the previous one ([`KernelError::UnorderedBars`] naming its
    /// stream position), a date `calendar` does not know
    /// ([`KernelError::CalendarUnknown`]), a price scale other than its
    /// session's ([`KernelError::MixedScale`]), and an overflowing total.
    pub fn push(
        &mut self,
        bar: &Bar,
        calendar: &dyn MarketCalendar,
    ) -> Result<SessionAdmission, KernelError> {
        if calendar.market() != self.market {
            return Err(KernelError::InvalidParameter {
                name: "calendar",
                reason: format!(
                    "a {} calendar cannot classify {} bars",
                    calendar.market(),
                    self.market
                ),
            });
        }
        if let Some(last) = self.last_ts_ns
            && bar.ts_ns() <= last
        {
            return Err(KernelError::UnorderedBars(self.offered));
        }
        let tz = market_tz(self.market);
        let date = local_datetime(bar.ts_ns(), tz).date_naive();
        let day = match self.day {
            Some(day) if day.date == date => day,
            _ => DayFacts::read(calendar, date)?,
        };
        let offered = self.offered.checked_add(1).ok_or(KernelError::Overflow)?;

        let (session, excluded, admission) = match day.session {
            // A closed day has no session to add to or to open.
            None => (
                self.session,
                self.excluded.checked_add(1).ok_or(KernelError::Overflow)?,
                SessionAdmission::Excluded,
            ),
            Some(interval) => {
                let (held, excluded) = match self.session {
                    Some(held) if held.interval == interval => (held, self.excluded),
                    _ => (
                        SessionTotals::open(interval, day.hours, bar.price_scale())?,
                        0,
                    ),
                };
                if bar.price_scale() != held.price_scale {
                    return Err(KernelError::MixedScale {
                        left: held.price_scale,
                        right: bar.price_scale(),
                    });
                }
                let state = day.hours.state_at(local_minute(bar.ts_ns(), tz));
                let inside = interval.start_ns <= bar.ts_ns() && bar.ts_ns() < interval.end_ns;
                if SessionPolicy::RegularOnly.admits(state) && inside {
                    (Some(held.admit(bar)?), excluded, SessionAdmission::Admitted)
                } else {
                    (
                        Some(held),
                        excluded.checked_add(1).ok_or(KernelError::Overflow)?,
                        SessionAdmission::Excluded,
                    )
                }
            }
        };

        self.last_ts_ns = Some(bar.ts_ns());
        self.offered = offered;
        self.day = Some(day);
        self.session = session;
        self.excluded = excluded;
        Ok(admission)
    }

    /// Market whose bars this accumulates.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Grid of the bars it accepts (`S1` or `M1`).
    pub const fn source_tf(&self) -> Timeframe {
        self.source_tf
    }

    /// The held session's interval, `None` before any bar of a trading day.
    pub fn session(&self) -> Option<SessionInterval> {
        self.session.map(|held| held.interval)
    }

    /// Regular open of the held session — its identity for the pairing rule
    /// (module doc).
    pub fn session_start_ns(&self) -> Option<i64> {
        self.session.map(|held| held.interval.start_ns)
    }

    /// Volume continuous matching printed in the held session (scale 0).
    /// `Some(0)` from the session's first bar until its first admitted one.
    pub fn session_volume(&self) -> Option<Qty> {
        self.session.map(|held| held.volume)
    }

    /// Traded value of the held session at the bars' price scale, or `None`
    /// when no session is held or an admitted bar reported no turnover.
    pub fn session_turnover(&self) -> Option<Money> {
        self.session.and_then(|held| held.turnover)
    }

    /// Bars admitted into the held session.
    pub fn admitted(&self) -> u32 {
        self.session.map_or(0, |held| held.admitted)
    }

    /// Bars not admitted since the held session opened (since construction
    /// while none is held): auctions, pre-/after-hours and closed-day prints.
    pub const fn excluded(&self) -> u32 {
        self.excluded
    }
}

// ── a finished session's totals ───────────────────────────────────────────────

/// The step of a finished session's cumulative volume profile
/// ([`RegularTotals::profile`]): every 30 minutes from the regular open — the
/// time-of-day RVOL's past sessions (STR-32 §0-2 `rvol_tod`), interpolated
/// linearly inside a step by the reader.
pub const PROFILE_STEP_NS: i64 = 30 * 60 * 1_000_000_000;

/// What continuous matching printed in one finished session of one
/// instrument ([`regular_session_totals`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegularTotals {
    /// The session's regular open.
    pub session_start_ns: i64,
    /// Volume admitted (scale 0).
    pub volume: Qty,
    /// Traded value admitted, at the bars' price scale; `None` when an
    /// admitted bar reported none.
    pub turnover: Option<Money>,
    /// Bars admitted.
    pub admitted: u32,
    /// Bars of the date not admitted: the closing auction, pre- and
    /// after-hours prints.
    pub excluded: u32,
    /// The admitted volume cumulated through each [`PROFILE_STEP_NS`] step of
    /// the session: `profile[k]` = the volume of the admitted bars that began
    /// before `open + (k + 1) × step`; one entry per step of the session's
    /// length (a partial last step counts whole), the last equal to `volume`.
    pub profile: Vec<i64>,
}

/// The rule [`regular_session_totals`] sums a finished session under, named
/// wherever its totals are kept: the regular-session book's cache
/// (`stock-host` `composition/regular_sessions`) reads only a file summed under
/// this rule. Bump with any change to the aggregation — what the accumulator
/// admits and sums, and what the book keeps of a day (a minute whose turnover
/// is not trusted carries none) — or the totals kept under the old one are
/// served as this one's.
pub const REGULAR_SESSION_TOTALS_RULE: &str = "regular_sessions.v2";

/// One instrument's totals of the finished session of `date` from its bars of
/// that date, in strictly increasing time: the bars through a fresh
/// [`SessionAccumulator`] — the live accumulation's own rule, so a baseline
/// built of these counts exactly what a session's accumulation counts (the KR
/// 15:30 closing auction, the US 16:00:00 closing cross and every pre- and
/// after-hours print left out).
///
/// `None` when no bar is given or `date` holds no session. Refused: a bar of
/// another local date, and every [`SessionAccumulator::push`] refusal.
pub fn regular_session_totals(
    market: MarketId,
    source_tf: Timeframe,
    calendar: &dyn MarketCalendar,
    date: NaiveDate,
    bars: &[Bar],
) -> Result<Option<RegularTotals>, KernelError> {
    let tz = market_tz(market);
    let mut accumulator = SessionAccumulator::new(market, source_tf)?;
    // Each admitted bar's start and the volume it added.
    let mut added: Vec<(i64, i64)> = Vec::new();
    for bar in bars {
        let day = local_datetime(bar.ts_ns(), tz).date_naive();
        if day != date {
            return Err(KernelError::InvalidParameter {
                name: "bars",
                reason: format!("a bar of {day} among the bars of {date}"),
            });
        }
        let before = accumulator
            .session_volume()
            .map_or(0, |volume| volume.raw());
        accumulator.push(bar, calendar)?;
        let after = accumulator
            .session_volume()
            .map_or(0, |volume| volume.raw());
        if after > before {
            added.push((bar.ts_ns(), after - before));
        }
    }
    let (Some(session_start_ns), Some(volume)) =
        (accumulator.session_start_ns(), accumulator.session_volume())
    else {
        return Ok(None);
    };
    let length = crate::resample::session_interval(Timeframe::D1, calendar, date)?
        .map_or(0, |interval| {
            interval.end_ns.saturating_sub(session_start_ns)
        });
    let length = u64::try_from(length.max(1)).map_err(|_| KernelError::Overflow)?;
    let step_ns = u64::try_from(PROFILE_STEP_NS).map_err(|_| KernelError::Overflow)?;
    let steps =
        usize::try_from(length.div_ceil(step_ns).max(1)).map_err(|_| KernelError::Overflow)?;
    let mut profile = vec![0_i64; steps];
    for (start, volume) in added {
        let step = usize::try_from(start.saturating_sub(session_start_ns).max(0) / PROFILE_STEP_NS)
            .map_err(|_| KernelError::Overflow)?
            .min(steps - 1);
        profile[step] = profile[step]
            .checked_add(volume)
            .ok_or(KernelError::Overflow)?;
    }
    let mut running = 0_i64;
    for slot in &mut profile {
        running = running.checked_add(*slot).ok_or(KernelError::Overflow)?;
        *slot = running;
    }
    Ok(Some(RegularTotals {
        session_start_ns,
        volume,
        turnover: accumulator.session_turnover(),
        admitted: accumulator.admitted(),
        excluded: accumulator.excluded(),
        profile,
    }))
}

/// The cumulative volume of `profile` ([`RegularTotals::profile`]) at
/// `elapsed_ns` into the session, interpolated linearly inside its step (the
/// volume before the first step's end grows from 0 at the open); past the
/// last step, the session's total. `None` for an empty profile or a negative
/// offset.
pub fn profile_at(profile: &[i64], elapsed_ns: i64) -> Option<i64> {
    if elapsed_ns < 0 {
        return None;
    }
    let last = *profile.last()?;
    let step = usize::try_from(elapsed_ns / PROFILE_STEP_NS).ok()?;
    if step >= profile.len() {
        return Some(last);
    }
    let low = if step == 0 { 0 } else { profile[step - 1] };
    let high = profile[step];
    let within = i128::from(elapsed_ns % PROFILE_STEP_NS);
    let value = i128::from(low)
        + (i128::from(high) - i128::from(low)) * within / i128::from(PROFILE_STEP_NS);
    i64::try_from(value).ok()
}

// ── session time ──────────────────────────────────────────────────────────────

/// Regular-session time between two instants: the length of `[from_ns, to_ns)`
/// that lies inside sessions (C12).
///
/// Nights, weekends and holidays add nothing; an early close adds its short
/// session; a DST change moves only the UTC instants of the local boundaries.
/// An instant outside every session contributes nothing, so the clock stands
/// still between a session's completion and the next open.
///
/// `None` when `calendar` describes another market, when `from_ns > to_ns`,
/// or when `calendar` does not know the local date of either instant or of any
/// day between them — an age that cannot be measured is unknown, never zero.
/// The cost is one calendar lookup per local date in the span.
pub fn session_elapsed_ns(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    from_ns: i64,
    to_ns: i64,
) -> Option<i64> {
    if calendar.market() != market || from_ns > to_ns {
        return None;
    }
    let tz = market_tz(market);
    let last = local_datetime(to_ns, tz).date_naive();
    let mut date = local_datetime(from_ns, tz).date_naive();
    let mut elapsed: i64 = 0;
    loop {
        if let Some(interval) = session_interval(Timeframe::D1, calendar, date).ok()? {
            let start = interval.start_ns.max(from_ns);
            let end = interval.end_ns.min(to_ns);
            if start < end {
                elapsed = elapsed.checked_add(end.checked_sub(start)?)?;
            }
        }
        if date >= last {
            return Some(elapsed);
        }
        date = date.checked_add_days(Days::new(1))?;
    }
}

/// The latest instant `to` at which [`session_elapsed_ns`]`(calendar, market, from_ns, to)` is
/// still at most `budget_ns` — the session-time deadline of something observed at `from_ns`:
/// `session_elapsed_ns(.., to) <= budget_ns` exactly when `from_ns <= to <= deadline`.
///
/// It walks the sessions from `from_ns`'s local date (as [`session_elapsed_ns`] does) until their
/// time passes the budget, so one call costs what one [`session_elapsed_ns`] to the deadline does
/// — a caller that checks the same observation again and again keeps the deadline and compares
/// instants (2026-10-25: the freshness sweep re-walked every lane's days on every tick, ~340 ms a
/// tick at the US board). `None` when the calendar is another market's, a session cannot be
/// read, the arithmetic overflows, or no deadline falls within `max_days` local dates — the
/// caller then asks [`session_elapsed_ns`] itself.
pub fn session_budget_end_ns(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    from_ns: i64,
    budget_ns: i64,
    max_days: u32,
) -> Option<i64> {
    if calendar.market() != market || budget_ns < 0 {
        return None;
    }
    let tz = market_tz(market);
    let mut date = local_datetime(from_ns, tz).date_naive();
    let mut elapsed: i64 = 0;
    for _ in 0..max_days {
        if let Some(interval) = session_interval(Timeframe::D1, calendar, date).ok()? {
            let start = interval.start_ns.max(from_ns);
            if start < interval.end_ns {
                let length = interval.end_ns.checked_sub(start)?;
                // Strictly past the budget inside this session: the deadline is in it. A session
                // that ends exactly on the budget keeps the observation fresh until the next one.
                if elapsed.checked_add(length)? > budget_ns {
                    return start.checked_add(budget_ns.checked_sub(elapsed)?);
                }
                elapsed = elapsed.checked_add(length)?;
            }
        }
        date = date.checked_add_days(Days::new(1))?;
    }
    None
}

/// How far a session has run at an instant: elapsed session time over the
/// session's length, both in nanoseconds, with `0 <= elapsed <= length`.
///
/// Built only by [`session_elapsed_fraction`]; it carries the session it
/// measures ([`SessionFraction::session_start_ns`]) for the pairing rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionFraction {
    session_start_ns: i64,
    elapsed_ns: i64,
    length_ns: i64,
}

impl SessionFraction {
    /// Regular open of the measured session.
    pub const fn session_start_ns(&self) -> i64 {
        self.session_start_ns
    }

    /// Session time elapsed at the instant, clamped to `[0, length]`.
    pub const fn elapsed_ns(&self) -> i64 {
        self.elapsed_ns
    }

    /// The session's length (390 minutes for a full KR or US session).
    pub const fn length_ns(&self) -> i64 {
        self.length_ns
    }
}

/// The fraction of `at_ns`'s session that has elapsed at `at_ns`: `0` before
/// the open, `elapsed / length` inside, `1` (elapsed = length) from the
/// session's completion on.
///
/// The session is the one of `at_ns`'s exchange-local date. `None` when
/// `calendar` describes another market or does not know that date, and also
/// on a closed day, which has no session to be a fraction of.
///
/// Exact to the nanosecond. The legacy fraction (`intraday_signals.py:399-427`,
/// `kis_indicator_feed.py:451-482`) truncates the instant to its minute, counts
/// at least one minute, and is `None` ("do not normalize") outside
/// `[open, close)`. The paces agree wherever the legacy one is defined in the
/// session: every minute-aligned instant gives the same fraction from the
/// first minute on, and the one-minute minimum sits under the 0.05 floor.
/// After the close, `1` reproduces the legacy raw ratio. Before the open the
/// legacy ratio is raw while this fraction is `0` (floored to 0.05); under the
/// pairing rule (module doc) the volume there is zero, so both paces are zero.
pub fn session_elapsed_fraction(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    at_ns: i64,
) -> Option<SessionFraction> {
    if calendar.market() != market {
        return None;
    }
    let date = local_datetime(at_ns, market_tz(market)).date_naive();
    let interval = session_interval(Timeframe::D1, calendar, date).ok()??;
    let length_ns = interval.end_ns.checked_sub(interval.start_ns)?;
    if length_ns <= 0 {
        return None;
    }
    let elapsed_ns = at_ns.checked_sub(interval.start_ns)?.clamp(0, length_ns);
    Some(SessionFraction {
        session_start_ns: interval.start_ns,
        elapsed_ns,
        length_ns,
    })
}

// ── RVOL ─────────────────────────────────────────────────────────────────────

/// Session volume as a full-day pace against the 20-day average volume:
/// `session_volume / avg_volume_20 / max(0.05, min(1, fraction))`
/// (`intraday_signals.py:430-458`, `kis_indicator_feed.py:432-449`), at
/// [`RVOL_SCALE`].
///
/// Computed exactly — both volumes at their own scales, the fraction as a ratio
/// of nanoseconds — and rounded once, half to even, to scale 4: the same
/// result as CPython `round(rvol, 4)` on the legacy float wherever the float is
/// not within its own error of a rounding boundary.
///
/// `Ok(None)` when an input is missing or `avg_volume_20 <= 0` (no baseline is
/// not a denominator). The legacy pace treats a missing fraction as "do not
/// normalize"; here it is missing (C4, fail-closed). A zero volume is a real
/// `0` pace — whether zero is measurable is [`rvol_band`]'s question. A
/// negative volume is [`KernelError::InvalidParameter`], and a pace that leaves
/// the `i64` range at scale 4 is [`KernelError::Overflow`].
pub fn rvol_pace(
    session_volume: Option<Qty>,
    avg_volume_20: Option<Fixed>,
    fraction: Option<SessionFraction>,
) -> Result<Option<Fixed>, KernelError> {
    let (Some(volume), Some(average), Some(fraction)) = (session_volume, avg_volume_20, fraction)
    else {
        return Ok(None);
    };
    if average.raw() <= 0 {
        return Ok(None);
    }
    if volume.raw() < 0 {
        return Err(KernelError::InvalidParameter {
            name: "session_volume",
            reason: format!(
                "a session volume cannot be negative, got raw {}",
                volume.raw()
            ),
        });
    }

    // volume / average = (v · 10^sa) / (a · 10^sv), one power of ten cancelled.
    let (mut volume_num, mut volume_den) = (i128::from(volume.raw()), i128::from(average.raw()));
    if average.scale() >= volume.scale() {
        volume_num = checked_mul(volume_num, pow10(average.scale() - volume.scale())?)?;
    } else {
        volume_den = checked_mul(volume_den, pow10(volume.scale() - average.scale())?)?;
    }

    // 1 / max(floor, min(1, e / L)) = (10 000 · L) / max(floor_bp · L, 10 000 · min(e, L)).
    let length = i128::from(fraction.length_ns);
    let elapsed = i128::from(fraction.elapsed_ns).min(length);
    let time_num = checked_mul(length, i128::from(BP_PER_UNIT))?;
    let time_den = checked_mul(length, i128::from(ELAPSED_FRACTION_FLOOR_BP))?
        .max(checked_mul(elapsed, i128::from(BP_PER_UNIT))?);

    // Reduce before multiplying so realistic inputs never approach the i128 range.
    let (volume_num, volume_den) = reduce(volume_num, volume_den);
    let (time_num, time_den) = reduce(time_num, time_den);
    let (volume_num, time_den) = reduce(volume_num, time_den);
    let (time_num, volume_den) = reduce(time_num, volume_den);

    let numerator = checked_mul(checked_mul(volume_num, time_num)?, pow10(RVOL_SCALE)?)?;
    let denominator = checked_mul(volume_den, time_den)?;
    let raw = i64::try_from(div_round_half_even(numerator, denominator))
        .map_err(|_| KernelError::Overflow)?;
    Ok(Some(Fixed::new(raw, RVOL_SCALE)?))
}

/// RVOL thresholds: CONFIRMED at or above `high`, SOFT_ZONE at or above `low`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RvolBands {
    high: Fixed,
    low: Fixed,
}

impl RvolBands {
    /// Builds a band pair, requiring `0 < low <= high`. The legacy classifier
    /// silently lowers `low` to `high` when a clamp inverts them
    /// (`rvol_band.py:228-229`); a producer of adaptive bands states ordered
    /// thresholds instead, and an inverted or non-positive pair is refused.
    pub fn new(high: Fixed, low: Fixed) -> Result<RvolBands, KernelError> {
        if low.raw() <= 0 {
            return Err(KernelError::InvalidParameter {
                name: "low",
                reason: format!("an RVOL threshold must be positive, got raw {}", low.raw()),
            });
        }
        if compare(low, high) == Ordering::Greater {
            return Err(KernelError::InvalidParameter {
                name: "low",
                reason: format!(
                    "low {}e-{} lies above high {}e-{}",
                    low.raw(),
                    low.scale(),
                    high.raw(),
                    high.scale()
                ),
            });
        }
        Ok(RvolBands { high, low })
    }

    /// CONFIRMED threshold.
    pub const fn high(&self) -> Fixed {
        self.high
    }

    /// SOFT_ZONE threshold.
    pub const fn low(&self) -> Fixed {
        self.low
    }
}

/// Where a measurable RVOL sits against a band pair (`rvol_band.py:228-238`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RvolBand {
    /// `rvol >= high`: the volume condition holds outright.
    Confirmed,
    /// `low <= rvol < high`: holds only with a corroborating condition.
    SoftZone,
    /// `0 < rvol < low`: volume alone cannot satisfy the condition.
    Weak,
}

impl RvolBand {
    /// Every variant, strongest first.
    pub const ALL: [RvolBand; 3] = [RvolBand::Confirmed, RvolBand::SoftZone, RvolBand::Weak];

    /// Stable contract string — the `rvol_band` code of `SESSION.ACTIVITY`.
    pub const fn code(self) -> &'static str {
        match self {
            RvolBand::Confirmed => "CONFIRMED",
            RvolBand::SoftZone => "SOFT_ZONE",
            RvolBand::Weak => "WEAK",
        }
    }
}

/// The band `rvol` falls in, or `None` when it is not measurable.
///
/// A reading `<= 0` is UNKNOWN, not WEAK (`rvol_band.py:17-33,141-153`, DK-18
/// S3): before the open every volume is zero, so a zero pace is "not yet
/// measured" rather than "low". The caller publishes no band for `None` (C7:
/// rvol unknown → `rvol_band` absent). Comparisons are exact across scales.
pub fn rvol_band(rvol: Fixed, bands: &RvolBands) -> Option<RvolBand> {
    if rvol.raw() <= 0 {
        return None;
    }
    Some(if compare(rvol, bands.high) != Ordering::Less {
        RvolBand::Confirmed
    } else if compare(rvol, bands.low) != Ordering::Less {
        RvolBand::SoftZone
    } else {
        RvolBand::Weak
    })
}

// ── exact integer helpers ─────────────────────────────────────────────────────

/// `Fixed::new` for this module's constants, evaluated at compile time: an
/// out-of-contract scale fails the build instead of reaching a caller.
const fn fixed_const(raw: i64, scale: u8) -> Fixed {
    let built = Fixed::new(raw, scale);
    let value = match &built {
        Ok(value) => Some(*value),
        Err(_) => None,
    };
    // `DomainError` owns heap data, whose destructor cannot run in a const
    // context; the result has been read, so forgetting it drops nothing live.
    core::mem::forget(built);
    match value {
        Some(value) => value,
        None => panic!("fixed_const: scale outside the numeric contract"),
    }
}

/// Exact order of two decimals of any in-contract scales. `|raw| < 2^63` and
/// `scale <= 18`, so `raw × 10^18 < 2^127`: widening cannot overflow `i128`.
fn compare(left: Fixed, right: Fixed) -> Ordering {
    let scale = left.scale().max(right.scale());
    let widen =
        |value: Fixed| i128::from(value.raw()) * 10_i128.pow(u32::from(scale - value.scale()));
    widen(left).cmp(&widen(right))
}

fn pow10(exp: u8) -> Result<i128, KernelError> {
    10_i128
        .checked_pow(u32::from(exp))
        .ok_or(KernelError::Overflow)
}

fn checked_mul(left: i128, right: i128) -> Result<i128, KernelError> {
    left.checked_mul(right).ok_or(KernelError::Overflow)
}

/// Greatest common divisor of two non-negative integers (`gcd(0, n) = n`).
fn gcd(mut left: i128, mut right: i128) -> i128 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

/// `num / den` in lowest terms, for `num >= 0` and `den > 0`.
fn reduce(num: i128, den: i128) -> (i128, i128) {
    let divisor = gcd(num, den);
    (num / divisor, den / divisor)
}

/// `num / den` rounded to the nearest integer, an exact half to the even
/// neighbour (CPython `round`), for `num >= 0` and `den > 0`.
fn div_round_half_even(num: i128, den: i128) -> i128 {
    let quotient = num / den;
    let remainder = num % den;
    match remainder.cmp(&(den - remainder)) {
        Ordering::Less => quotient,
        Ordering::Greater => quotient + 1,
        Ordering::Equal => quotient + (quotient & 1),
    }
}
