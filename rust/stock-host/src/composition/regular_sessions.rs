//! The regular-session totals of past sessions — the same-source denominators
//! of `SESSION.ACTIVITY` (`derive.rs`, "Session activity"): the RVOL baseline
//! and the `STRATEGY.md` §5-1 X-1 floor.
//!
//! # Why
//!
//! The session's accumulation sums one source's regular-session prints
//! (`stock_data::intraday::SessionAccumulator`, continuous matching only: KR
//! the KRX `J` division without the 15:20–15:30 closing auction, US the
//! exchange prints without the 16:00:00 closing cross). Until 2026-10-05 its
//! RVOL was paced against the mean daily volume of the `D1` bars — KR the KRX
//! full day (the closing auction and, since 2026-09-14, the after-market), US
//! the consolidated tape, about twice the exchange prints — and X-1 compared
//! it with each market's full-day universe floor
//! (`docs/research/2026-10-05-volume-basis.md`, `…-consumers.md` items 1, 2
//! and 4). The lead's basis decision (2026-10-05): the numerator and the
//! denominator share the basis — the same source, the regular session, the
//! auctions excluded — and the legacy pace and thresholds stay.
//!
//! # What is held
//!
//! [`RegularDay`]s of past sessions, per market, date and instrument: what the
//! live accumulation would have summed of the instrument's minutes that day —
//! the day's minutes through [`regular_session_totals`] (the accumulator
//! itself), so a baseline counts exactly what a session's accumulation
//! counts. A minute whose turnover is not trusted leaves its day's turnover
//! unknown, never a partial sum. Each held day carries the instant its
//! generation was committed; a question asked as of a cutoff reads only the
//! days committed at or before it — the session's regular open — so every
//! decision of a session reads the same days whenever it is asked.
//!
//! # The answers
//!
//! * [`RegularSessionBook::rvol_baseline`] — the mean regular volume of the
//!   instrument's newest [`BASELINE_SESSIONS`] **known** sessions before the
//!   session — a session is known when its day is held and holds the
//!   instrument — walking back at most [`BASELINE_LOOKBACK_SESSIONS`]
//!   sessions; fewer is [`RvolBaseline::NotReady`] with why (the legacy
//!   `avg_volume_20` meaning — no shorter mean).
//! * [`RegularSessionBook::kr_x1_floor`] — `stock_strategy::x1_floor::kr_x1_floor`
//!   over the cross-sections of the sessions ending at the month anchor of
//!   the latest completed session (`liquidity_floor.rs`, as the §2 universe
//!   floor), each instrument's regular turnover beside its market cap.
//! * [`RegularSessionBook::us_x1_floor`] — `stock_strategy::x1_floor::us_x1_floor`
//!   over the instrument's sessions before the session: its regular turnover
//!   beside the consolidated day's official traded value.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;
use stock_data::bar::{Bar, scale_factor};
use stock_data::calendar::MarketCalendar;
use stock_data::intraday::regular_session_totals;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_strategy::universe::{CrossRow, LOOKBACK_SESSIONS};
use stock_strategy::x1_floor::{ShareRow, X1Floor, kr_x1_floor, us_x1_floor};

use super::liquidity_floor::{month_anchor, previous_session};
use super::{CompositionError, Result};

/// Sessions the RVOL baseline averages: the legacy `avg_volume_20` window.
pub const BASELINE_SESSIONS: usize = 20;
/// Sessions the baseline walks back for its known ones.
pub const BASELINE_LOOKBACK_SESSIONS: usize = 3 * BASELINE_SESSIONS;
/// Sessions an X-1 floor reads at most: the kernels' `3 × LOOKBACK_SESSIONS`.
const X1_SESSIONS_READ: usize = 3 * LOOKBACK_SESSIONS;

/// What the live accumulation would have summed of one instrument's minutes
/// of one past session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RegularDay {
    /// Regular-session volume, auctions excluded.
    pub volume: i64,
    /// Regular-session traded value at `price_scale`; `None` when a minute's
    /// turnover was missing or not trusted.
    pub turnover: Option<i64>,
    /// The minutes' price scale.
    pub price_scale: u8,
}

impl RegularDay {
    /// The traded value in money units.
    pub fn turnover_money(&self) -> Option<f64> {
        self.turnover
            .map(|raw| raw as f64 / scale_factor(self.price_scale))
    }
}

/// One past session's days, as one committed generation gave them.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HeldSession {
    /// The generation read; 0 for a day stated directly
    /// ([`RegularSessionBook::hold`]).
    generation: u64,
    committed_at_ns: i64,
    days: BTreeMap<String, RegularDay>,
}

/// The RVOL baseline of one instrument for one session (module doc).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum RvolBaseline {
    Ready {
        /// Mean regular volume of the sessions read.
        mean_volume: f64,
        /// Sessions averaged ([`BASELINE_SESSIONS`]).
        sessions: usize,
        first: NaiveDate,
        last: NaiveDate,
        /// Sessions walked past: not held, not knowable at the cutoff, or
        /// without the instrument.
        skipped: usize,
    },
    NotReady {
        reason: String,
        sessions: usize,
        skipped: usize,
    },
}

/// The KR X-1 floor of a session and what it read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KrX1Reading {
    /// The latest completed session the reading is for.
    pub latest: NaiveDate,
    /// The month anchor the samples end at; `None` when the calendar does not
    /// know a day of the month.
    pub anchor: Option<NaiveDate>,
    /// What was knowable: days committed and caps at or before it.
    pub cutoff_ns: i64,
    pub floor: X1Floor,
}

/// The past sessions' regular totals (module doc).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegularSessionBook {
    sessions: BTreeMap<(&'static str, NaiveDate), HeldSession>,
}

impl RegularSessionBook {
    /// Holds `days` — one past session's regular totals by instrument — of
    /// `market`'s `date`, as committed at `committed_at_ns` — a day stated
    /// directly (a test, a replay), which the next refresh replaces with the
    /// lake's generation when it holds one.
    pub fn hold(
        &mut self,
        market: MarketId,
        date: NaiveDate,
        committed_at_ns: i64,
        days: BTreeMap<String, RegularDay>,
    ) {
        self.sessions.insert(
            (market.code(), date),
            HeldSession {
                generation: 0,
                committed_at_ns,
                days,
            },
        );
    }

    /// Whether `market`'s `date` is held, and its generation's commit instant.
    pub fn held(&self, market: MarketId, date: NaiveDate) -> Option<i64> {
        self.sessions
            .get(&(market.code(), date))
            .map(|held| held.committed_at_ns)
    }

    /// Forgets `market`'s days before `oldest`.
    pub fn forget_before(&mut self, market: MarketId, oldest: NaiveDate) {
        self.sessions
            .retain(|(code, date), _| *code != market.code() || *date >= oldest);
    }

    /// The day of `instrument` in `market`'s `date`, knowable at `cutoff_ns`.
    fn day(
        &self,
        market: MarketId,
        date: NaiveDate,
        instrument: &str,
        cutoff_ns: i64,
    ) -> Option<&RegularDay> {
        self.sessions
            .get(&(market.code(), date))
            .filter(|held| held.committed_at_ns <= cutoff_ns)
            .and_then(|held| held.days.get(instrument))
    }

    /// The RVOL baseline of `instrument` for `session`, as knowable at
    /// `cutoff_ns` (module doc).
    pub fn rvol_baseline(
        &self,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
    ) -> RvolBaseline {
        let mut volumes: Vec<(NaiveDate, i64)> = Vec::new();
        let mut skipped = 0;
        let mut day = session;
        for _ in 0..BASELINE_LOOKBACK_SESSIONS {
            let Some(before) = previous_session(calendar, day) else {
                break;
            };
            day = before;
            match self.day(market, day, instrument, cutoff_ns) {
                Some(held) => volumes.push((day, held.volume)),
                None => skipped += 1,
            }
            if volumes.len() == BASELINE_SESSIONS {
                break;
            }
        }
        if volumes.len() < BASELINE_SESSIONS {
            return RvolBaseline::NotReady {
                reason: format!(
                    "{} known regular sessions of {instrument} in the {BASELINE_LOOKBACK_SESSIONS} before {session}, fewer than {BASELINE_SESSIONS} ({skipped} skipped)",
                    volumes.len()
                ),
                sessions: volumes.len(),
                skipped,
            };
        }
        let total: i128 = volumes.iter().map(|(_, volume)| i128::from(*volume)).sum();
        #[allow(clippy::cast_precision_loss)]
        let mean_volume = total as f64 / BASELINE_SESSIONS as f64;
        RvolBaseline::Ready {
            mean_volume,
            sessions: volumes.len(),
            first: volumes.last().map_or(session, |(day, _)| *day),
            last: volumes.first().map_or(session, |(day, _)| *day),
            skipped,
        }
    }

    /// The KR X-1 floor for a decision whose latest completed session is
    /// `latest`, as knowable at `cutoff_ns`; `cap` = an instrument's market
    /// cap as of a session (`liquidity_floor::cap_as_of`) (module doc).
    pub fn kr_x1_floor(
        &self,
        calendar: &dyn MarketCalendar,
        latest: NaiveDate,
        cutoff_ns: i64,
        cap: impl Fn(&str, NaiveDate) -> Option<f64>,
    ) -> KrX1Reading {
        let anchor = month_anchor(calendar, latest);
        let mut sessions: Vec<NaiveDate> = Vec::new();
        if let Some(anchor) = anchor {
            sessions.push(anchor);
            while sessions.len() < X1_SESSIONS_READ {
                let Some(before) = sessions
                    .last()
                    .and_then(|day| previous_session(calendar, *day))
                else {
                    break;
                };
                sessions.push(before);
            }
        }
        let newest_first = sessions.into_iter().map(|date| {
            let cross = self
                .sessions
                .get(&(MarketId::Kr.code(), date))
                .filter(|held| held.committed_at_ns <= cutoff_ns)
                .map(|held| {
                    held.days
                        .iter()
                        .map(|(instrument, day)| CrossRow {
                            turnover: day.turnover_money(),
                            market_cap: cap(instrument, date),
                        })
                        .collect()
                })
                .unwrap_or_default();
            (date, cross)
        });
        KrX1Reading {
            latest,
            anchor,
            cutoff_ns,
            floor: kr_x1_floor(newest_first),
        }
    }

    /// The US X-1 floor of `instrument` for `session`, as knowable at
    /// `cutoff_ns`; `consolidated` = the official traded value of its
    /// consolidated `D1` bar of a session, in dollars (module doc).
    pub fn us_x1_floor(
        &self,
        calendar: &dyn MarketCalendar,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
        consolidated: impl Fn(NaiveDate) -> Option<f64>,
    ) -> X1Floor {
        let mut sessions: Vec<NaiveDate> = Vec::new();
        let mut day = session;
        while sessions.len() < X1_SESSIONS_READ {
            let Some(before) = previous_session(calendar, day) else {
                break;
            };
            sessions.push(before);
            day = before;
        }
        us_x1_floor(sessions.into_iter().map(|date| {
            (
                date,
                ShareRow {
                    regular: self
                        .day(MarketId::Us, date, instrument, cutoff_ns)
                        .and_then(RegularDay::turnover_money),
                    consolidated: consolidated(date),
                },
            )
        }))
    }
}

/// Sessions the book reads back from the session before the instant's local
/// date: what the baseline ([`BASELINE_LOOKBACK_SESSIONS`]) and the KR X-1
/// floor (as many back from the month anchor, itself up to a month back) can
/// reach.
pub const READ_SESSIONS: usize = 90;

/// What one [`RegularSessionBook::refresh`] did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RegularReadReport {
    /// Sessions read and held: date, generation, instruments.
    pub read: Vec<(NaiveDate, u64, usize)>,
    /// Sessions whose committed generation could not be used, and why
    /// (`lake_intraday::SessionSkip` codes).
    pub skipped: Vec<(NaiveDate, &'static str)>,
    /// Instrument-days not read whole, and why.
    pub dropped: Vec<String>,
}

impl RegularSessionBook {
    /// Reads `market`'s past sessions under the canonical lake `root` as
    /// knowable at `now` (module doc): back from the session before `now`'s
    /// local date over at most [`READ_SESSIONS`] sessions, a day whose
    /// committed generation the book does not hold is read by the seed's own
    /// rules (`lake_intraday::read_minute_partition`: a whole day, committed
    /// after its close and at or before `now`, an instrument's day with a row
    /// that cannot be read dropped whole) and held; a day held at its current
    /// generation is not read again, and days before the window are
    /// forgotten. A minute whose turnover is not trusted (its quality other
    /// than `HEALTHY`) is summed without it. Refused: a partition that cannot
    /// be read, or a day whose minutes the accumulator refuses.
    pub fn refresh(
        &mut self,
        root: &std::path::Path,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        now: crate::service::Time,
    ) -> std::result::Result<RegularReadReport, String> {
        use stock_data::calendar::{local_datetime, market_tz};
        use stock_data::resample::session_interval;
        use stock_provider::orchestrator::registry::ProviderId;

        use super::lake_intraday::{MinuteLabel, minute_partition, read_minute_partition};

        let label = MinuteLabel {
            provider: ProviderId::new("regular-sessions").map_err(|error| error.to_string())?,
            route: "OHLCV.M1".to_owned(),
        };
        let today = local_datetime(now.unix_ns, market_tz(market)).date_naive();
        let mut report = RegularReadReport::default();
        let mut window: Vec<NaiveDate> = Vec::new();
        let mut day = today;
        while window.len() < READ_SESSIONS {
            let Some(before) = previous_session(calendar, day) else {
                break;
            };
            window.push(before);
            day = before;
        }
        for date in &window {
            let partition = minute_partition(market, *date).map_err(|error| error.to_string())?;
            let dir = stock_lake::layout::partition_dir(
                root,
                stock_stream::pipeline::BARS_DATASET,
                &partition,
            )
            .map_err(|error| error.to_string())?;
            let current =
                stock_lake::layout::read_current(&dir).map_err(|error| error.to_string())?;
            let Some(current) = current else {
                continue;
            };
            if self
                .sessions
                .get(&(market.code(), *date))
                .is_some_and(|held| held.generation == current)
            {
                continue;
            }
            let Some(close_ns) = session_interval(Timeframe::D1, calendar, *date)
                .map_err(|error| error.to_string())?
                .map(|interval| interval.end_ns)
            else {
                continue;
            };
            let (entry, used, dropped) =
                read_minute_partition(root, market, *date, close_ns, now, None, &label)
                    .map_err(|error| error.to_string())?;
            report.dropped.extend(dropped);
            let Some(session) = used else {
                if let Some(skip) = entry.skipped {
                    report.skipped.push((*date, skip.code()));
                }
                continue;
            };
            let minutes: BTreeMap<String, Vec<Bar>> = session
                .minutes
                .into_iter()
                .map(|(instrument, day)| {
                    let bars = day
                        .into_values()
                        .map(|held| {
                            if held.provenance.quality == stock_domain::quality::Quality::Healthy {
                                Ok(held.bar)
                            } else {
                                let bar = held.bar;
                                Bar::with_turnover(
                                    bar.ts_ns(),
                                    bar.open(),
                                    bar.high(),
                                    bar.low(),
                                    bar.close(),
                                    bar.volume(),
                                    None,
                                )
                                .map_err(|error| error.to_string())
                            }
                        })
                        .collect::<std::result::Result<Vec<_>, String>>()?;
                    Ok((instrument, bars))
                })
                .collect::<std::result::Result<_, String>>()?;
            let days = regular_days(market, calendar, *date, &minutes)
                .map_err(|error| error.to_string())?;
            report.read.push((*date, current, days.len()));
            self.sessions.insert(
                (market.code(), *date),
                HeldSession {
                    generation: current,
                    committed_at_ns: session.received_ns,
                    days,
                },
            );
        }
        if let Some(oldest) = window.last() {
            self.forget_before(market, *oldest);
        }
        Ok(report)
    }
}

/// One past session's [`RegularDay`]s from its minutes by instrument (each
/// in strictly increasing time; a minute whose turnover is not trusted
/// carries none): each instrument's minutes through
/// [`regular_session_totals`]. An instrument the session admitted nothing of
/// is held with zero volume — its day was received whole. Refused: every
/// refusal of the accumulator, and a total that does not fit.
pub fn regular_days(
    market: MarketId,
    calendar: &dyn MarketCalendar,
    date: NaiveDate,
    minutes: &BTreeMap<String, Vec<Bar>>,
) -> Result<BTreeMap<String, RegularDay>> {
    let mut days = BTreeMap::new();
    for (instrument, bars) in minutes {
        let Some(first) = bars.first() else {
            continue;
        };
        let totals = regular_session_totals(market, Timeframe::M1, calendar, date, bars)
            .map_err(|error| CompositionError::Contract(format!("{instrument} {date}: {error}")))?;
        let Some(totals) = totals else {
            continue;
        };
        days.insert(
            instrument.clone(),
            RegularDay {
                volume: totals.volume.raw(),
                turnover: totals.turnover.map(|money| money.raw()),
                price_scale: first.price_scale(),
            },
        );
    }
    Ok(days)
}
