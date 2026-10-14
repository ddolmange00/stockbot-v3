//! The regular-session totals of past sessions — the same-source denominators
//! of `SESSION.ACTIVITY` (`derive.rs`, "Session activity"): the RVOL baseline
//! and the `STRATEGY.md` §5-1 X-1 floor.
//!
//! The feature layer's regular-volume lane (the feature-layer design §11 1-b): moved from the
//! host's `composition/regular_sessions.rs` with its rules and tests unchanged — the book, its
//! answers, the as-of-the-open choice of a generation and the totals' rule. What stays the
//! host's is input and output: the lake read behind [`RegularSessionSource`], and the cache file
//! ([`RegularSessionBook::absorb`] before a refresh, [`RegularSessionBook::sessions`] after it).
//! The share-count ledger arrives as the layer's [`ShareLedger`], which the host fills from its
//! own (`execution::share_actions::ShareActions`).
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
//! [`RegularDay`]s of past sessions, per market, date, generation and
//! instrument: what the live accumulation would have summed of the
//! instrument's minutes that day — the day's minutes through
//! [`regular_session_totals`] (the accumulator itself), so a baseline counts
//! exactly what a session's accumulation counts. A minute whose turnover is not
//! trusted leaves its day's turnover unknown, never a partial sum.
//!
//! # As of the open
//!
//! For each date the book holds the newest generation committed at or before
//! the instant a session's decisions are measured as of: the regular open of
//! the session in progress, or — between sessions — the instant of the read.
//! A day re-committed after a session opened (a `--revise` backfill) is not
//! that session's: every decision of the session, a restart's journal replay
//! included, reads the generation that was current at its open — the lake's
//! earlier generation (`stock_lake::reader::read_generation`, the host's
//! [`RegularSessionSource`]), or the held one (the host's cache) when the lake
//! collected it. The next session reads the new one.
//!
//! # The cache
//!
//! The host keeps what a refresh read per market in one Arrow IPC file under the
//! runtime's state directory (`regular_sessions_<market>.arrow`), keyed by
//! `(date, generation)`, with the rule it was summed under
//! (`stock_data::intraday::REGULAR_SESSION_TOTALS_RULE`, bumped with any
//! change to the aggregation) and a SHA-256 of its content: a boot reads only
//! the dates whose generation the cache does not hold. A cache of another rule, another market or another content is
//! not trusted — recomputed from the lake, and said so. The book takes a loaded
//! file through [`RegularSessionBook::absorb`] and hands what to write through
//! [`RegularSessionBook::sessions`]; the file itself is the host's.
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
//!   over the instrument's sessions before the session: its regular volume
//!   beside the consolidated day's volume.

use std::collections::BTreeMap;

use chrono::{Datelike, Days, NaiveDate};
use serde::Serialize;
use stock_data::bar::{Bar, scale_factor};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::intraday::regular_session_totals;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_strategy::universe::{CrossRow, LOOKBACK_SESSIONS, anchor_session};
use stock_strategy::x1_floor::{ShareRow, X1Floor, kr_x1_floor, us_x1_floor};

/// Sessions the RVOL baseline averages: the legacy `avg_volume_20` window.
pub const BASELINE_SESSIONS: usize = 20;
/// Sessions the baseline walks back for its known ones.
pub const BASELINE_LOOKBACK_SESSIONS: usize = 3 * BASELINE_SESSIONS;
/// Sessions an X-1 floor reads at most: the kernels' `3 × LOOKBACK_SESSIONS`.
const X1_SESSIONS_READ: usize = 3 * LOOKBACK_SESSIONS;
/// Generations walked back from `CURRENT` for the one knowable at an instant.
const GENERATIONS_BACK: u64 = 16;

/// The steps of a held day's cumulative profile ([`RegularDay::profile`]): a
/// 390-minute session is 13 [`stock_data::intraday::PROFILE_STEP_NS`] steps,
/// one spare.
pub const PROFILE_STEPS: usize = 14;

/// What the live accumulation would have summed of one instrument's minutes
/// of one past session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RegularDay {
    /// Regular-session volume, auctions excluded.
    pub volume: i64,
    /// The admitted volume cumulated through each 30-minute step from the open
    /// (`stock_data::intraday::RegularTotals::profile`), the steps past the
    /// session's end holding its total — the time-of-day RVOL's past sessions.
    pub profile: [i64; PROFILE_STEPS],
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

/// One past session's days, as one committed generation gave them — what the host's cache file
/// holds per `(date, generation)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldSession {
    /// When the generation was committed (received whole).
    pub committed_at_ns: i64,
    /// Each instrument's day.
    pub days: BTreeMap<String, RegularDay>,
}

/// The RVOL baseline of one instrument for one session (module doc).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum RvolBaseline {
    /// The mean over [`BASELINE_SESSIONS`] known sessions.
    Ready {
        /// Mean regular volume of the sessions read.
        mean_volume: f64,
        /// Sessions averaged ([`BASELINE_SESSIONS`]).
        sessions: usize,
        /// The oldest session averaged.
        first: NaiveDate,
        /// The newest session averaged.
        last: NaiveDate,
        /// Sessions walked past: not held, not knowable at the cutoff, or
        /// without the instrument.
        skipped: usize,
    },
    /// No baseline, and why.
    NotReady {
        /// Why: too few known sessions, or a share action without a factor in the window.
        reason: String,
        /// Known sessions found.
        sessions: usize,
        /// Sessions walked past.
        skipped: usize,
    },
}

/// The share-count ledger of one instrument as knowable at a cutoff — what the baselines rebase
/// past sessions' volumes by (review E-X2). The host fills it from its own
/// (`execution::share_actions::ShareActions`, `PriceBasisBook::share_actions`): each action with a
/// factor by its ex-date, each without one by its date; a ledger date that is no `YYYY-MM-DD`
/// reaches no window, so the host leaves it out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareLedger {
    /// With a factor, ex-date begun, oldest first.
    pub known: Vec<KnownShareAction>,
    /// Without one.
    pub unresolved: Vec<UnresolvedShareAction>,
}

/// A share action with a factor: a split, reverse split, bonus issue or capital reduction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnownShareAction {
    /// Its ex-date.
    pub ex_date: NaiveDate,
    /// New shares per old share, as `num / den`.
    pub num: i64,
    /// See [`KnownShareAction::num`].
    pub den: i64,
}

/// A share action the ledger states no factor for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnresolvedShareAction {
    /// Its ex-date, or its record date when no ex-date is stated.
    pub date: NaiveDate,
    /// Why no factor, as the ledger says it.
    pub status: String,
}

/// New shares per old share between `day` and `session` (review E-X2): the
/// product of the share factors of `actions` whose ex-date is after `day` and
/// on or before `session` — what a volume (or a cumulative volume profile) of
/// `day` is multiplied by to count in `session`'s shares. 1 with no ledger or
/// no such action. Shared by every baseline over past sessions' volumes.
#[allow(clippy::cast_precision_loss)]
pub fn share_rebase(actions: Option<&ShareLedger>, day: NaiveDate, session: NaiveDate) -> f64 {
    actions.map_or(1.0, |actions| {
        actions
            .known
            .iter()
            .filter(|action| day < action.ex_date && action.ex_date <= session)
            .map(|action| action.num as f64 / action.den as f64)
            .product()
    })
}

/// The first share action of `actions` dated after `first` and on or before
/// `session` that states no factor — a baseline over that window would mix
/// two share counts, so it is no baseline (review E-X2).
pub fn unresolved_share_action(
    actions: Option<&ShareLedger>,
    first: NaiveDate,
    session: NaiveDate,
) -> Option<&UnresolvedShareAction> {
    actions?
        .unresolved
        .iter()
        .find(|action| first < action.date && action.date <= session)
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
    /// The kernel's floor over the cross-sections read.
    pub floor: X1Floor,
}

/// The past sessions' regular totals (module doc).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegularSessionBook {
    /// Every generation read or loaded, by `(market, date, generation)`.
    store: BTreeMap<(&'static str, NaiveDate, u64), HeldSession>,
    /// The generation each date is read at (module doc, "As of the open").
    chosen: BTreeMap<(&'static str, NaiveDate), u64>,
}

impl RegularSessionBook {
    /// Holds `days` — one past session's regular totals by instrument — of
    /// `market`'s `date`, as committed at `committed_at_ns` — a day stated
    /// directly (a test, a replay), generation 0, which the next refresh
    /// replaces with the lake's generation when it holds one.
    pub fn hold(
        &mut self,
        market: MarketId,
        date: NaiveDate,
        committed_at_ns: i64,
        days: BTreeMap<String, RegularDay>,
    ) {
        self.store.insert(
            (market.code(), date, 0),
            HeldSession {
                committed_at_ns,
                days,
            },
        );
        self.chosen.insert((market.code(), date), 0);
    }

    /// The generation `market`'s `date` is read at, when one is.
    pub fn held(&self, market: MarketId, date: NaiveDate) -> Option<u64> {
        self.chosen.get(&(market.code(), date)).copied()
    }

    fn session(&self, market: MarketId, date: NaiveDate) -> Option<&HeldSession> {
        let generation = self.chosen.get(&(market.code(), date))?;
        self.store.get(&(market.code(), date, *generation))
    }

    /// What is held of `market`, oldest first: each date's instruments and
    /// how many of them carry a known regular turnover.
    pub fn held_days(&self, market: MarketId) -> Vec<(NaiveDate, usize, usize)> {
        self.chosen
            .keys()
            .filter(|(code, _)| *code == market.code())
            .filter_map(|(_, date)| {
                let held = self.session(market, *date)?;
                let known = held
                    .days
                    .values()
                    .filter(|day| day.turnover.is_some())
                    .count();
                Some((*date, held.days.len(), known))
            })
            .collect()
    }

    /// Forgets `market`'s days before `oldest`.
    pub fn forget_before(&mut self, market: MarketId, oldest: NaiveDate) {
        self.store
            .retain(|(code, date, _), _| *code != market.code() || *date >= oldest);
        self.chosen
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
        self.session(market, date)
            .filter(|held| held.committed_at_ns <= cutoff_ns)
            .and_then(|held| held.days.get(instrument))
    }

    /// The cumulative regular volumes of `instrument` at `elapsed_ns` into
    /// each of its newest [`BASELINE_SESSIONS`] known sessions before
    /// `session`, as knowable at `cutoff_ns` — the time-of-day RVOL's past
    /// sessions (`stock_data::intraday::profile_at`, interpolated inside a
    /// step), with no share-count ledger read: the profiles as stored. `Err` =
    /// `(cause, number, why)` ([`Self::tod_baseline_on`]).
    pub fn tod_baseline(
        &self,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
        elapsed_ns: i64,
    ) -> std::result::Result<Vec<i64>, (&'static str, i64, String)> {
        self.tod_baseline_on(
            market, calendar, instrument, session, cutoff_ns, elapsed_ns, None,
        )
    }

    /// [`Self::tod_baseline`] on `session`'s share count (review E-X2, as
    /// [`Self::rvol_baseline_on`]): each past session's cumulative volume ×
    /// [`share_rebase`] of `actions` (the ledger knowable at the cutoff). Fewer
    /// known sessions is `RVOL_TOD_BASELINE_SHORT` with how many; a share
    /// action without a factor inside the window ([`unresolved_share_action`])
    /// is `RVOL_TOD_SPLIT_UNRESOLVED`, naming its date and status — the
    /// sessions would be on two share counts.
    #[allow(clippy::too_many_arguments)]
    pub fn tod_baseline_on(
        &self,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
        elapsed_ns: i64,
        actions: Option<&ShareLedger>,
    ) -> std::result::Result<Vec<i64>, (&'static str, i64, String)> {
        let mut past: Vec<(NaiveDate, i64)> = Vec::with_capacity(BASELINE_SESSIONS);
        let mut day = session;
        for _ in 0..BASELINE_LOOKBACK_SESSIONS {
            let Some(before) = previous_session(calendar, day) else {
                break;
            };
            day = before;
            if let Some(held) = self.day(market, day, instrument, cutoff_ns)
                && let Some(volume) = stock_data::intraday::profile_at(&held.profile, elapsed_ns)
            {
                past.push((day, volume));
            }
            if past.len() == BASELINE_SESSIONS {
                break;
            }
        }
        if past.len() < BASELINE_SESSIONS {
            return Err((
                "RVOL_TOD_BASELINE_SHORT",
                i64::try_from(past.len()).unwrap_or(i64::MAX),
                format!(
                    "{} known sessions of {instrument} before {session}, fewer than {BASELINE_SESSIONS}",
                    past.len()
                ),
            ));
        }
        let first = past.last().map_or(session, |(day, _)| *day);
        if let Some(action) = unresolved_share_action(actions, first, session) {
            return Err((
                "RVOL_TOD_SPLIT_UNRESOLVED",
                1,
                format!(
                    "a share action of {instrument} on {} inside the baseline window \
                     {first}..{session} states no factor ({})",
                    action.date, action.status
                ),
            ));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let rebased = past
            .into_iter()
            .map(|(day, volume)| {
                (volume as f64 * share_rebase(actions, day, session)).round() as i64
            })
            .collect();
        Ok(rebased)
    }

    /// The cumulative regular profiles ([`RegularDay::profile`]) of `instrument`'s newest
    /// [`BASELINE_SESSIONS`] known sessions before `session`, as knowable at `cutoff_ns`, on
    /// `session`'s share count as [`Self::tod_baseline_on`] puts them — what the derivation's
    /// intraday setups read the time-of-day RVOL against at any offset (`derive.rs`,
    /// "Intraday setups"). The same refusals: `RVOL_TOD_BASELINE_SHORT` with how many,
    /// `RVOL_TOD_SPLIT_UNRESOLVED`.
    #[allow(clippy::too_many_arguments)]
    pub fn tod_profiles_on(
        &self,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
        actions: Option<&ShareLedger>,
    ) -> std::result::Result<Vec<[i64; PROFILE_STEPS]>, (&'static str, i64, String)> {
        let mut past: Vec<(NaiveDate, [i64; PROFILE_STEPS])> =
            Vec::with_capacity(BASELINE_SESSIONS);
        let mut day = session;
        for _ in 0..BASELINE_LOOKBACK_SESSIONS {
            let Some(before) = previous_session(calendar, day) else {
                break;
            };
            day = before;
            if let Some(held) = self.day(market, day, instrument, cutoff_ns) {
                past.push((day, held.profile));
            }
            if past.len() == BASELINE_SESSIONS {
                break;
            }
        }
        if past.len() < BASELINE_SESSIONS {
            return Err((
                "RVOL_TOD_BASELINE_SHORT",
                i64::try_from(past.len()).unwrap_or(i64::MAX),
                format!(
                    "{} known sessions of {instrument} before {session}, fewer than {BASELINE_SESSIONS}",
                    past.len()
                ),
            ));
        }
        let first = past.last().map_or(session, |(day, _)| *day);
        if let Some(action) = unresolved_share_action(actions, first, session) {
            return Err((
                "RVOL_TOD_SPLIT_UNRESOLVED",
                1,
                format!(
                    "a share action of {instrument} on {} inside the baseline window \
                     {first}..{session} states no factor ({})",
                    action.date, action.status
                ),
            ));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let rebased = past
            .into_iter()
            .map(|(day, profile)| {
                let factor = share_rebase(actions, day, session);
                profile.map(|volume| (volume as f64 * factor).round() as i64)
            })
            .collect();
        Ok(rebased)
    }

    /// The RVOL baseline of `instrument` for `session`, as knowable at
    /// `cutoff_ns` (module doc), with no share-count ledger read: the
    /// sessions' volumes as stored.
    pub fn rvol_baseline(
        &self,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
    ) -> RvolBaseline {
        self.rvol_baseline_on(market, calendar, instrument, session, cutoff_ns, None)
    }

    /// [`Self::rvol_baseline`] on `session`'s share count (review E-X2): a
    /// session's volume before a split, reverse split, bonus issue or capital
    /// reduction of `actions` — the ledger as knowable at the cutoff
    /// (`PriceBasisBook::share_actions`) — is counted in the new shares, × the
    /// share factors of the actions with an ex-date after it, through
    /// `session`. An action in the window without a factor is `NotReady`,
    /// naming it: a mean over two share counts would read a 1:10 split as ten
    /// times the volume for nineteen sessions.
    pub fn rvol_baseline_on(
        &self,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
        actions: Option<&ShareLedger>,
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
        let first = volumes.last().map_or(session, |(day, _)| *day);
        if let Some(action) = unresolved_share_action(actions, first, session) {
            return RvolBaseline::NotReady {
                reason: format!(
                    "a share action of {instrument} on {} inside the baseline window {first}..{session} \
                     states no factor ({}): the sessions are on two share counts",
                    action.date, action.status
                ),
                sessions: volumes.len(),
                skipped,
            };
        }
        #[allow(clippy::cast_precision_loss)]
        let total: f64 = volumes
            .iter()
            .map(|(day, volume)| *volume as f64 * share_rebase(actions, *day, session))
            .sum();
        #[allow(clippy::cast_precision_loss)]
        let mean_volume = total / BASELINE_SESSIONS as f64;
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
                .session(MarketId::Kr, date)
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
    /// `cutoff_ns`; `consolidated` = the volume of its consolidated `D1` bar
    /// of a session (module doc).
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
            #[allow(clippy::cast_precision_loss)]
            let regular = self
                .day(MarketId::Us, date, instrument, cutoff_ns)
                .map(|held| held.volume as f64);
            (
                date,
                ShareRow {
                    regular,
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
    /// The instant each date was read as of (module doc, "As of the open").
    pub as_of_ns: i64,
    /// Sessions read from the lake and held: date, generation, instruments.
    pub read: Vec<(NaiveDate, u64, usize)>,
    /// Sessions taken from the cache: date, generation.
    pub cached: Vec<(NaiveDate, u64)>,
    /// Sessions whose generation could not be used, and why
    /// (`lake_intraday::SessionSkip` codes, `NOT_YET_KNOWABLE` for a date with
    /// no generation committed by the instant).
    pub skipped: Vec<(NaiveDate, &'static str)>,
    /// Instrument-days not read whole, and why.
    pub dropped: Vec<String>,
    /// What the cache file said: loaded, not there, refused (and why), written — the host's
    /// entries, around [`RegularSessionBook::refresh`], which leaves it empty.
    pub cache: Vec<String>,
}

impl RegularReadReport {
    /// Whether the refresh did nothing worth reporting.
    pub fn is_quiet(&self) -> bool {
        self.read.is_empty()
            && self.cached.is_empty()
            && self.skipped.is_empty()
            && self.dropped.is_empty()
            && self.cache.is_empty()
    }
}

/// What the book reads past sessions from — the host's canonical lake, its minute partitions by
/// the seed's own rules (`lake_intraday::read_minute_partition`).
pub trait RegularSessionSource {
    /// The `CURRENT` generation of `date`'s minute partition; `None` when the lake holds none.
    ///
    /// # Errors
    ///
    /// A partition that cannot be read.
    fn current(&mut self, date: NaiveDate) -> Result<Option<u64>, String>;

    /// The instant `generation` of `date` was committed (its manifest's); `None` when the lake
    /// collected it.
    ///
    /// # Errors
    ///
    /// A manifest that cannot be read for another reason.
    fn committed_at(&mut self, date: NaiveDate, generation: u64) -> Result<Option<i64>, String>;

    /// `generation` of `date`, a session closing at `close_ns`, read whole: a day committed after
    /// its close, an instrument's day with a row that cannot be read dropped whole.
    ///
    /// # Errors
    ///
    /// A partition that cannot be read.
    fn read(
        &mut self,
        date: NaiveDate,
        close_ns: i64,
        generation: u64,
    ) -> Result<SourceDay, String>;
}

/// One past session as a [`RegularSessionSource`] read it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceDay {
    /// The day, when it could be used.
    pub read: Option<ReadDay>,
    /// Why it could not, when the source says (`lake_intraday::SessionSkip` codes).
    pub skipped: Option<&'static str>,
    /// Instrument-days not read whole, and why.
    pub dropped: Vec<String>,
}

/// A past session read whole.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadDay {
    /// When it was received (its generation committed).
    pub received_ns: i64,
    /// Each instrument's minutes in strictly increasing time, with each minute's quality.
    pub minutes: BTreeMap<String, Vec<(Bar, Quality)>>,
}

impl RegularSessionBook {
    /// Reads `market`'s past sessions from `source` as knowable at `now_ns` (module doc): back
    /// from the session before `now_ns`'s local date over at most [`READ_SESSIONS`] sessions,
    /// each date at the newest generation committed at or before the regular open of the session
    /// in progress at `now_ns` — or `now_ns` itself between sessions — taken from what the book
    /// holds when it holds it (the host's cache loaded through [`Self::absorb`]), else read from
    /// the source. A date held at that generation is not read again; days before the window are
    /// forgotten. A minute whose turnover is not trusted (its quality other than `HEALTHY`) is
    /// summed without it. Answers what was done and whether the book's sessions changed (the
    /// host then writes its cache, [`Self::sessions`]).
    ///
    /// # Errors
    ///
    /// A partition that cannot be read, or a day whose minutes the accumulator refuses.
    pub fn refresh(
        &mut self,
        source: &mut dyn RegularSessionSource,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        now_ns: i64,
    ) -> Result<(RegularReadReport, bool), String> {
        let today = local_datetime(now_ns, market_tz(market)).date_naive();
        let as_of = match session_interval(Timeframe::D1, calendar, today) {
            Ok(Some(open)) if open.start_ns <= now_ns && now_ns < open.end_ns => open.start_ns,
            _ => now_ns,
        };
        let mut report = RegularReadReport {
            as_of_ns: as_of,
            ..RegularReadReport::default()
        };
        let mut changed = false;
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
            let Some(current) = source.current(*date)? else {
                continue;
            };
            // The newest generation committed by the instant: the store's own
            // instant where it holds it, else the generation's manifest; a
            // collected one ends the walk.
            let mut chosen: Option<u64> = None;
            let mut generation = current;
            for _ in 0..GENERATIONS_BACK {
                let committed = match self.store.get(&(market.code(), *date, generation)) {
                    Some(held) => Some(held.committed_at_ns),
                    None => source.committed_at(*date, generation)?,
                };
                match committed {
                    Some(at) if at <= as_of => {
                        chosen = Some(generation);
                        break;
                    }
                    Some(_) if generation > 1 => generation -= 1,
                    _ => break,
                }
            }
            // The lake collected it: the cache's newest one knowable then.
            if chosen.is_none() {
                chosen = self
                    .store
                    .range((market.code(), *date, 0)..=(market.code(), *date, current))
                    .filter(|(_, held)| held.committed_at_ns <= as_of)
                    .map(|((_, _, generation), _)| *generation)
                    .next_back();
            }
            let Some(generation) = chosen else {
                report.skipped.push((*date, "NOT_YET_KNOWABLE"));
                self.chosen.remove(&(market.code(), *date));
                continue;
            };
            if self.chosen.get(&(market.code(), *date)) == Some(&generation) && generation != 0 {
                continue;
            }
            if self.store.contains_key(&(market.code(), *date, generation)) {
                self.chosen.insert((market.code(), *date), generation);
                report.cached.push((*date, generation));
                continue;
            }
            let Some(close_ns) = session_interval(Timeframe::D1, calendar, *date)
                .map_err(|error| error.to_string())?
                .map(|interval| interval.end_ns)
            else {
                continue;
            };
            let SourceDay {
                read,
                skipped,
                dropped,
            } = source.read(*date, close_ns, generation)?;
            report.dropped.extend(dropped);
            let Some(session) = read else {
                if let Some(skip) = skipped {
                    report.skipped.push((*date, skip));
                }
                continue;
            };
            // An untrusted minute's turnover left out: part of the totals'
            // rule (`REGULAR_SESSION_TOTALS_RULE`) — a change here bumps it.
            let minutes: BTreeMap<String, Vec<Bar>> = session
                .minutes
                .into_iter()
                .map(|(instrument, day)| {
                    let bars = day
                        .into_iter()
                        .map(|(bar, quality)| {
                            if quality == Quality::Healthy {
                                Ok(bar)
                            } else {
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
                        .collect::<Result<Vec<_>, String>>()?;
                    Ok((instrument, bars))
                })
                .collect::<Result<_, String>>()?;
            let days = regular_days(market, calendar, *date, &minutes)?;
            report.read.push((*date, generation, days.len()));
            self.store.insert(
                (market.code(), *date, generation),
                HeldSession {
                    committed_at_ns: session.received_ns,
                    days,
                },
            );
            self.chosen.insert((market.code(), *date), generation);
            changed = true;
        }
        if let Some(oldest) = window.last() {
            let before = self.store.len();
            self.forget_before(market, *oldest);
            changed |= self.store.len() != before;
        }
        Ok((report, changed))
    }

    /// Takes `market`'s sessions the host's cache file held, by `(date, generation)` — before a
    /// refresh, so it reads only the dates whose generation the file does not hold. A generation
    /// the book already holds keeps the book's.
    pub fn absorb(
        &mut self,
        market: MarketId,
        sessions: impl IntoIterator<Item = ((NaiveDate, u64), HeldSession)>,
    ) {
        for ((date, generation), held) in sessions {
            self.store
                .entry((market.code(), date, generation))
                .or_insert(held);
        }
    }

    /// `market`'s sessions the host's cache file is to hold: every generation read, by
    /// `(date, generation)` — not the days stated directly ([`Self::hold`], generation 0).
    pub fn sessions(&self, market: MarketId) -> Vec<((NaiveDate, u64), &HeldSession)> {
        self.store
            .iter()
            .filter(|((code, _, generation), _)| *code == market.code() && *generation != 0)
            .map(|((_, date, generation), held)| ((*date, *generation), held))
            .collect()
    }
}

/// The first open session of `latest`'s month, on or before `latest`; `None` when the calendar
/// does not know a day of the month up to `latest` (the host's `liquidity_floor.rs`, "Anchor" —
/// the §2 universe floor's anchor, moved with the book).
pub fn month_anchor(calendar: &dyn MarketCalendar, latest: NaiveDate) -> Option<NaiveDate> {
    let mut sessions = Vec::new();
    let mut day = latest.with_day(1)?;
    while day <= latest {
        if calendar.is_open_day(day)? {
            sessions.push(day);
        }
        day = day.succ_opt()?;
    }
    anchor_session(&sessions)
}

/// Calendar days a trading-day walk looks before giving up (unknown) — the host's
/// `derive_acc.rs` `AXIS_SCAN_DAYS`.
const SCAN_DAYS: u64 = 31;

/// The session before `session` on `calendar` — the latest completed session a decision of
/// `session` knows; `None` when a day on the way is unknown or none lies within 31 days (the
/// host's `liquidity_floor.rs`, through `derive_acc.rs` `walk`).
pub fn previous_session(calendar: &dyn MarketCalendar, session: NaiveDate) -> Option<NaiveDate> {
    let mut cursor = session;
    for _ in 0..SCAN_DAYS {
        cursor = cursor.checked_sub_days(Days::new(1))?;
        if calendar.is_open_day(cursor)? {
            return Some(cursor);
        }
    }
    None
}

/// One past session's [`RegularDay`]s from its minutes by instrument (each
/// in strictly increasing time; a minute whose turnover is not trusted
/// carries none): each instrument's minutes through
/// [`regular_session_totals`]. An instrument the session admitted nothing of
/// is held with zero volume — its day was received whole.
///
/// # Errors
///
/// Every refusal of the accumulator, and a total that does not fit — naming the instrument and
/// date.
pub fn regular_days(
    market: MarketId,
    calendar: &dyn MarketCalendar,
    date: NaiveDate,
    minutes: &BTreeMap<String, Vec<Bar>>,
) -> Result<BTreeMap<String, RegularDay>, String> {
    let mut days = BTreeMap::new();
    for (instrument, bars) in minutes {
        let Some(first) = bars.first() else {
            continue;
        };
        let totals = regular_session_totals(market, Timeframe::M1, calendar, date, bars)
            .map_err(|error| format!("{instrument} {date}: {error}"))?;
        let Some(totals) = totals else {
            continue;
        };
        if totals.profile.len() > PROFILE_STEPS {
            return Err(format!(
                "{instrument} {date}: a session of {} profile steps, more than {PROFILE_STEPS}",
                totals.profile.len()
            ));
        }
        let mut profile = [totals.volume.raw(); PROFILE_STEPS];
        profile[..totals.profile.len()].copy_from_slice(&totals.profile);
        days.insert(
            instrument.clone(),
            RegularDay {
                volume: totals.volume.raw(),
                profile,
                turnover: totals.turnover.map(|money| money.raw()),
                price_scale: first.price_scale(),
            },
        );
    }
    Ok(days)
}
