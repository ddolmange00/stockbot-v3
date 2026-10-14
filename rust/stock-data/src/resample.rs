//! Session-aligned resampling: 1-second or 1-minute bars -> a wider intraday
//! timeframe ([`resample`]), and intraday or daily bars -> the calendar-bounded
//! daily and weekly bars ([`resample_sessions`]).
//!
//! Port of `stockbot/market_data/bars/resample.py` (`resample_minute_bars`) with
//! its meaning unchanged, and with the bar contract of `plan/S8.md` §B (IN-0055)
//! made explicit in the type instead of living in a docstring:
//!
//! * **interval closure** — [`IntervalClosed`]; the Python original is
//!   left-closed `[start, end)`;
//! * **timestamp label** — [`BarLabel`]; the Python original stamps the bucket
//!   *start*;
//! * **session policy** — [`ResampleSpec::session_policy`] names which session
//!   states may enter a bar ([`SessionPolicy`]), and
//!   [`ResampleSpec::session`] carries the market and the caller's day verdict
//!   the states are read from. The grid offsets
//!   ([`ResampleSpec::tz_offset_ns`], [`ResampleSpec::session_anchor_offset_ns`])
//!   are inputs cross-checked against that market's table, never a hard-coded
//!   `09:00` (`plan/impl/IMP-20-KERNEL.md` §6, §7);
//! * **late tick grace** — [`ResampleSpec::late_tick_grace_ns`]; `0` reproduces
//!   the Python behaviour exactly;
//! * **finalized-bar revision** — [`ResampledBar::revision`], `0` for every bar
//!   this kernel emits. Re-aggregating a bucket after a late tick (revision > 0)
//!   is the live aggregator's job (S8 E), not this pure function's.
//!
//! # Source grids
//!
//! The source is `S1` or `M1`. `S1 -> M1` is the live roll-up's own step: the
//! stream aggregates prints into 1-second bars, and every wider bar comes out of
//! those through this one kernel, so a second tick-to-bar implementation never
//! exists (`plan/S8.md` §B, "상위 TF SSOT 하나"). A 1-second bar is classified by
//! the local minute it falls in — the same granularity the live aggregator reads
//! a print at — so `S1 -> M1` refuses exactly the seconds whose minute the live
//! `M1` aggregation refuses.
//!
//! # Look-ahead safety
//!
//! A bucket is emitted only when the input itself witnesses a bar at or after
//! its end (plus the grace window). The wall clock is never read, so replay and
//! live aggregation see the same boundary. A bucket still forming — and, by the
//! same conservative rule, a genuinely complete bucket with no later bar yet
//! observed — is withheld rather than published half-full.
//!
//! The witness is the tape's last bar **whatever the policy admits**: time has
//! passed on the tape regardless of which session the last print belongs to.
//! That is what makes a policy purely subtractive — narrowing the policy removes
//! members from bars, never changes which buckets are considered final.
//!
//! [`resample_until`] takes that witness as an argument instead: the instant of
//! a later source bar the caller has observed but does not hand over — the next
//! bar may belong to another session (a later trading day, the far side of a DST
//! change) that one call cannot contain. It must be at or after the tape's last
//! bar; an earlier "witness" would contradict the tape itself.
//!
//! # Calendar-bounded bars (`D1`, `W1`)
//!
//! A daily or weekly bar has no fixed width: a holiday removes a day, an early
//! close shortens one. [`session_interval`] reads the interval from the market's
//! session table and the caller's calendar — `[regular open of the first trading
//! day, session completion of the last)` — and [`resample_sessions`] aggregates
//! into it with the same OHLCV rule as the fixed grid. The start is the stamp a
//! lake `D1` row carries (`stock-migrate` `session_open_ns`); the end is the
//! instant the day's bar becomes final (`session_complete_minute`, early close
//! included). A day the calendar does not know is
//! [`KernelError::CalendarUnknown`], never a closed day.
//!
//! # no-trade vs missing feed vs policy
//!
//! A bucket with no admitted member bar is **not** emitted (Python does the same)
//! and is never zero-filled. This kernel deliberately does not decide whether a
//! hole is a halt/no-trade minute or a dropped feed — that verdict needs the
//! session calendar and the feed's own liveness, and belongs to the
//! `bar_integrity` kernel. What this kernel owes its consumers is the evidence:
//! [`ResampledBar::source_bar_count`] reports how many 1-minute bars actually
//! backed the aggregate, [`ResampledBar::excluded_by_policy`] how many the
//! session policy refused inside that same bucket, and
//! [`Resampled::excluded_by_policy`] how many it refused across the whole tape —
//! including the buckets that ended up emitting nothing at all. A refused bar is
//! counted, never silently dropped and never folded in as a zero.

use chrono::{Datelike, Days, NaiveDate, Offset, TimeZone};
use chrono_tz::Tz;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series};
use crate::calendar::MarketCalendar;
use crate::calendar::session::{
    KR_CONTINUOUS_OPEN, LocalMinute, SessionState, US_REGULAR_OPEN, local_datetime, local_minute,
    market_tz,
};
use crate::error::KernelError;

const NS_PER_SECOND: i64 = 1_000_000_000;
const NS_PER_MINUTE: i64 = 60_000_000_000;
const NS_PER_DAY: i64 = 86_400_000_000_000;

/// Fixed minute width of a timeframe, or `None` when it has none.
///
/// `S1` is narrower than a minute; `D1`/`W1` have no fixed minute width at
/// all — their boundaries come from the trading calendar (holidays, early
/// closes), so aggregating them is [`resample_sessions`]' job, not arithmetic
/// on a minute offset.
pub const fn timeframe_minutes(tf: Timeframe) -> Option<u32> {
    match tf {
        Timeframe::M1 => Some(1),
        Timeframe::M5 => Some(5),
        Timeframe::M15 => Some(15),
        Timeframe::M30 => Some(30),
        Timeframe::H1 => Some(60),
        Timeframe::S1 | Timeframe::D1 | Timeframe::W1 => None,
    }
}

/// Fixed width of a timeframe in nanoseconds, or `None` when the calendar owns
/// its boundaries (`D1`, `W1`).
///
/// `S1` is one second; the minute grid is [`timeframe_minutes`]'. The one place
/// a bar interval is derived by subtraction may use this and nothing else.
pub const fn fixed_width_ns(tf: Timeframe) -> Option<i64> {
    match tf {
        Timeframe::S1 => Some(NS_PER_SECOND),
        _ => match timeframe_minutes(tf) {
            // At most 60 minutes, so the product is far inside `i64`.
            Some(minutes) => Some(minutes as i64 * NS_PER_MINUTE),
            None => None,
        },
    }
}

/// The complete `width_ns` buckets of one session's minute `bars` (oldest first) from its
/// `open_ns` — the one roll-up of the M3 and M5 bars read off an M1 lane (lead 6e V7
/// 2026-10-14): each bucket made of the bars that began in it, only the buckets that ended at or
/// before `through_ns`. A minute without a bar adds nothing; the caller cuts `through_ns` at what
/// its lane was received through, so a minute missing before it traded nothing and none after it
/// is read.
///
/// # Errors
///
/// A width that is not positive, an unordered or mixed-scale slice, a bar before the open, an
/// overflow.
pub fn minute_buckets(
    bars: &[Bar],
    width_ns: i64,
    open_ns: i64,
    through_ns: i64,
) -> Result<Vec<Bar>, KernelError> {
    if width_ns <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "width_ns",
            reason: format!("a bucket is wider than 0 ns, got {width_ns}"),
        });
    }
    check_series(bars)?;
    let mut out: Vec<Bar> = Vec::new();
    let mut open_bucket: Option<(i64, Bar)> = None;
    let flush = |bucket: Option<(i64, Bar)>, out: &mut Vec<Bar>| -> Result<(), KernelError> {
        if let Some((start, bar)) = bucket {
            let end = start.checked_add(width_ns).ok_or(KernelError::Overflow)?;
            if end <= through_ns {
                out.push(bar);
            }
        }
        Ok(())
    };
    for bar in bars {
        let offset = bar
            .ts_ns()
            .checked_sub(open_ns)
            .ok_or(KernelError::Overflow)?;
        if offset < 0 {
            return Err(KernelError::InvalidParameter {
                name: "bars",
                reason: format!("a bar at {} began before the open {open_ns}", bar.ts_ns()),
            });
        }
        let start = open_ns + offset - offset % width_ns;
        open_bucket = match open_bucket {
            Some((held, merged)) if held == start => {
                let high = if bar.high().raw() > merged.high().raw() {
                    bar.high()
                } else {
                    merged.high()
                };
                let low = if bar.low().raw() < merged.low().raw() {
                    bar.low()
                } else {
                    merged.low()
                };
                let volume = merged
                    .volume()
                    .checked_add(bar.volume())
                    .ok_or(KernelError::Overflow)?;
                Some((
                    held,
                    Bar::new(held, merged.open(), high, low, bar.close(), volume)?,
                ))
            }
            other => {
                flush(other, &mut out)?;
                Some((
                    start,
                    Bar::new(
                        start,
                        bar.open(),
                        bar.high(),
                        bar.low(),
                        bar.close(),
                        bar.volume(),
                    )?,
                ))
            }
        };
    }
    flush(open_bucket, &mut out)?;
    Ok(out)
}

/// Which end of a bucket interval is inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntervalClosed {
    /// `[start, end)` — a bar exactly at `end` opens the next bucket. This is
    /// the Python original's behaviour.
    Left,
    /// `(start, end]` — a bar exactly at `start` closes the previous bucket.
    /// **Not implemented in this slice**: [`resample`] refuses it with
    /// [`KernelError::InvalidParameter`] rather than silently aggregating
    /// left-closed under a right-closed label.
    Right,
}

/// Which instant a resampled bar's timestamp names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarLabel {
    /// Bucket start. This is the Python original's behaviour.
    Start,
    /// Bucket end (exclusive boundary of a left-closed interval).
    End,
}

/// Number of [`SessionState`] variants — the width of a [`SessionStateSet`].
const SESSION_STATE_COUNT: usize = SessionState::ALL.len();

/// Bit slot of a session state inside a [`SessionStateSet`].
///
/// An exhaustive `match`, so adding a [`SessionState`] variant is a compile
/// error here (and changes `SESSION_STATE_COUNT`) instead of quietly landing in
/// no slot. The order is [`SessionState::ALL`]'s.
const fn state_index(state: SessionState) -> usize {
    match state {
        SessionState::PreOpen => 0,
        SessionState::OpenAuction => 1,
        SessionState::Regular => 2,
        SessionState::CloseAuction => 3,
        SessionState::AfterHours => 4,
        SessionState::Closed => 5,
        SessionState::Halted => 6,
    }
}

/// A non-empty set of session states, for [`SessionPolicy::Explicit`].
///
/// Non-empty is a constructor invariant ([`SessionStateSet::new`]), so an empty
/// policy — which would admit nothing while claiming to be a selection — cannot
/// be built, let alone reach [`resample`] (`IMP-CODE-RULES.md` §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionStateSet([bool; SESSION_STATE_COUNT]);

impl SessionStateSet {
    /// Builds the set. Duplicates are idempotent; an empty list is an error.
    pub fn new(states: &[SessionState]) -> Result<SessionStateSet, KernelError> {
        let mut bits = [false; SESSION_STATE_COUNT];
        for state in states {
            bits[state_index(*state)] = true;
        }
        if !bits.iter().any(|set| *set) {
            return Err(KernelError::InvalidParameter {
                name: "session_policy",
                reason: "an explicit session policy must name at least one session state"
                    .to_string(),
            });
        }
        Ok(SessionStateSet(bits))
    }

    /// Is `state` in the set?
    pub const fn contains(&self, state: SessionState) -> bool {
        self.0[state_index(state)]
    }

    /// The member states, in [`SessionState::ALL`] order.
    pub fn states(self) -> impl Iterator<Item = SessionState> {
        SessionState::ALL
            .into_iter()
            .filter(move |state| self.contains(*state))
    }
}

/// Which session states a bar may be built from (`IMP-20-KERNEL.md` §6:
/// "auction/after-hours 포함 여부 명시").
///
/// A session *anchor* aligns buckets; it is not a filter. Without this axis the
/// same tape would yield strategy-visible pre/post-market aggregates unless
/// every caller filtered them itself, which is exactly the live↔replay drift
/// IN-0055 forbids. There is no default: the caller states the policy, and an
/// unsupported combination is refused rather than approximated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionPolicy {
    /// Continuous matching only ([`SessionState::Regular`]).
    RegularOnly,
    /// Continuous matching plus both single-price auctions
    /// ([`SessionState::OpenAuction`], [`SessionState::CloseAuction`]).
    RegularWithAuctions,
    /// Every trading state the calendar can report: pre-open, both auctions,
    /// regular and after-hours. `Closed`/`Halted` prints are still refused —
    /// name them through [`SessionPolicy::Explicit`] if a venue really reports
    /// them. This is the Python original's behaviour (it filters nothing inside
    /// the session tape it is handed).
    Extended,
    /// An arbitrary, non-empty combination.
    Explicit(SessionStateSet),
}

impl SessionPolicy {
    /// [`SessionPolicy::Explicit`] from a list of states; empty is an error.
    pub fn explicit(states: &[SessionState]) -> Result<SessionPolicy, KernelError> {
        Ok(SessionPolicy::Explicit(SessionStateSet::new(states)?))
    }

    /// May a bar printed in `state` enter a bucket?
    pub const fn admits(&self, state: SessionState) -> bool {
        match self {
            SessionPolicy::RegularOnly => matches!(state, SessionState::Regular),
            SessionPolicy::RegularWithAuctions => matches!(
                state,
                SessionState::OpenAuction | SessionState::Regular | SessionState::CloseAuction
            ),
            SessionPolicy::Extended => matches!(
                state,
                SessionState::PreOpen
                    | SessionState::OpenAuction
                    | SessionState::Regular
                    | SessionState::CloseAuction
                    | SessionState::AfterHours
            ),
            SessionPolicy::Explicit(set) => set.contains(state),
        }
    }
}

/// The calendar facts the session policy is read against.
///
/// Both verdicts are the *caller's*: this kernel owns no holiday table and reads
/// no clock. They apply to every bar of one call, so a tape whose days disagree
/// (a holiday in the middle, an early close on one day only) is resampled one
/// day per call — the same rule [`ResampleSpec::tz_offset_ns`] already imposes
/// on a DST transition, and the per-bar offset check enforces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionContext {
    /// Market whose session table classifies these bars.
    pub market: MarketId,
    /// Was the exchange open on this tape's trading day? `false` makes every bar
    /// [`SessionState::Closed`], so only a policy naming `Closed` admits any.
    pub is_trading_day: bool,
    /// Does the regular session end early (US 13:00 ET)?
    pub early_close: bool,
    /// Explicit dated hours from the same calendar that supplies the session verdict.
    pub hours: Option<crate::calendar::SessionHours>,
}

impl SessionContext {
    /// Resolved dated hours, or the canonical schedule when no override is supplied.
    pub fn hours(self) -> crate::calendar::SessionHours {
        self.hours.unwrap_or_else(|| {
            crate::calendar::SessionHours::standard(self.market, self.early_close)
        })
    }

    /// Classifies a local minute under this context's calendar verdict and hours.
    pub fn state_at(self, local: LocalMinute) -> SessionState {
        if self.is_trading_day {
            self.hours().state_at(local)
        } else {
            SessionState::Closed
        }
    }
}

/// Local minute the regular session opens at, per market's own table.
///
/// Routing only — the boundaries themselves stay the named constants in
/// [`crate::calendar::session`], so this file still contains no wall-clock
/// literal.
const fn regular_open_minute(market: MarketId) -> LocalMinute {
    match market {
        MarketId::Kr => KR_CONTINUOUS_OPEN,
        MarketId::Us => US_REGULAR_OPEN,
    }
}

/// The resampling contract: source and target grid, session alignment, session
/// policy, interval closure, label and late-tick grace.
///
/// The fields are public because this is a parameter record, not a value object;
/// [`ResampleSpec::validate`] (also run by [`resample`]) is what rejects a
/// combination this kernel cannot honour, so no caller can get a wrong answer
/// out of a wrong spec — only an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResampleSpec {
    /// Grid of the input bars: [`Timeframe::S1`] or [`Timeframe::M1`].
    pub source_tf: Timeframe,
    /// Grid to aggregate onto. Must be wider than `source_tf` and have a fixed
    /// minute width (`M1`/`M5`/`M15`/`M30`/`H1`).
    pub target_tf: Timeframe,
    /// Which session states may enter a bar. No default; see [`SessionPolicy`].
    pub session_policy: SessionPolicy,
    /// Market and day verdict the policy is read against.
    pub session: SessionContext,
    /// Session open measured from exchange-local midnight, in ns
    /// (KR regular session `09:00` = `9 * 3600e9`). Must be within `[0, 24h)`
    /// **and** equal `session.market`'s regular open, so the bucket grid and the
    /// session table cannot drift apart; a mismatch is an error, not a silent
    /// re-anchoring.
    pub session_anchor_offset_ns: i64,
    /// Exchange-local UTC offset in ns (KST = `+9h`). Used to locate local
    /// midnight, which anchors the trading day of each bar.
    ///
    /// This is a **single fixed offset**: it cannot express a DST transition.
    /// Every bar is checked against the true offset of `session.market`'s zone
    /// at that instant, so a tape spanning a transition (or a wrong offset) is
    /// refused instead of silently re-labelled — call once per session with that
    /// session's offset.
    pub tz_offset_ns: i64,
    /// Interval closure. Only [`IntervalClosed::Left`] is implemented.
    pub interval_closed: IntervalClosed,
    /// Which instant the emitted bar's `ts_ns` names.
    pub label: BarLabel,
    /// Extra wait beyond the bucket end before it counts as final. `0` is the
    /// Python behaviour: the first bar at or after `end` finalizes the bucket.
    /// A positive value requires the witnessing bar to be at or after
    /// `end + grace`, so a tick that arrives slightly late is still folded in.
    /// Must be non-negative.
    pub late_tick_grace_ns: i64,
}

impl ResampleSpec {
    /// Checks the spec on its own, without any bars. [`resample`] runs this
    /// first, so a caller only needs it to fail fast at configuration time.
    ///
    /// The per-bar checks that need an instant — the exchange offset against the
    /// market's zone — can only run in [`resample`].
    pub fn validate(&self) -> Result<(), KernelError> {
        Plan::new(self).map(|_| ())
    }

    /// The spec of the trading day `at_ns` falls on, with every calendar fact
    /// read rather than stated: the market's regular open as the anchor, the
    /// zone's true UTC offset at `at_ns`, and `calendar`'s open-day and
    /// early-close verdict for that exchange-local date. Left-closed,
    /// start-labelled, no grace — the live roll-up's settings, where a late
    /// print arrives as a source revision rather than as a wait.
    ///
    /// One spec serves one session: a bucket's members all fall on the date it
    /// was built for, and a later trading day needs its own. A date `calendar`
    /// has no verdict for is [`KernelError::CalendarUnknown`], never a closed
    /// day.
    pub fn for_trading_day(
        source_tf: Timeframe,
        target_tf: Timeframe,
        session_policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
        at_ns: i64,
    ) -> Result<ResampleSpec, KernelError> {
        let market = calendar.market();
        let local = local_datetime(at_ns, market_tz(market));
        let date = local.date_naive();
        let is_trading_day = open_verdict(calendar, date)?;
        let early_close = is_trading_day && early_close_on(calendar, date)?;
        let hours = calendar.session_hours(date)?;
        let spec = ResampleSpec {
            source_tf,
            target_tf,
            session_policy,
            session: SessionContext {
                hours: Some(hours),
                market,
                is_trading_day,
                early_close,
            },
            session_anchor_offset_ns: i64::from(hours.regular_open.minutes_since_midnight())
                * NS_PER_MINUTE,
            tz_offset_ns: i64::from(local.offset().fix().local_minus_utc()) * NS_PER_SECOND,
            interval_closed: IntervalClosed::Left,
            label: BarLabel::Start,
            late_tick_grace_ns: 0,
        };
        spec.validate()?;
        Ok(spec)
    }

    /// `[start, end)` of the bucket `ts_ns` falls in on this spec's grid.
    ///
    /// The very arithmetic [`resample`] groups by, so a caller that assembles a
    /// bucket's members itself — the live bar lanes do, one bar at a time —
    /// cannot group them differently from the kernel that aggregates them.
    pub fn bucket_bounds(&self, ts_ns: i64) -> Result<(i64, i64), KernelError> {
        let key = Plan::new(self)?.bucket_of(ts_ns)?;
        Ok((key.start_ns, key.end_ns))
    }
}

/// One aggregated bar plus the provenance a consumer needs to judge it.
///
/// The OHLCV payload is a [`Bar`], so it re-enters every other kernel in this
/// crate unchanged and is re-checked by [`Bar::new`]'s invariants on the way
/// out. Construction is this module's alone — a `ResampledBar` that exists came
/// from a finalized bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResampledBar {
    bar: Bar,
    source_bar_count: u32,
    excluded_by_policy: u32,
    period_minutes: u32,
    revision: u32,
}

impl ResampledBar {
    /// The aggregated OHLCV bar. Its `ts_ns` follows the spec's [`BarLabel`].
    pub const fn bar(&self) -> Bar {
        self.bar
    }
    /// Bar timestamp (ns since unix epoch), labelled per the spec's [`BarLabel`].
    pub const fn ts_ns(&self) -> i64 {
        self.bar.ts_ns()
    }
    /// First member bar's open.
    pub const fn open(&self) -> Price {
        self.bar.open()
    }
    /// Highest high across member bars.
    pub const fn high(&self) -> Price {
        self.bar.high()
    }
    /// Lowest low across member bars.
    pub const fn low(&self) -> Price {
        self.bar.low()
    }
    /// Last member bar's close.
    pub const fn close(&self) -> Price {
        self.bar.close()
    }
    /// Summed volume.
    pub const fn volume(&self) -> i64 {
        self.bar.volume()
    }
    /// How many source bars the policy **admitted** into this aggregate. Fewer
    /// than `period_minutes - excluded_by_policy` means the bucket had holes;
    /// whether those are no-trade minutes or a feed gap is the `bar_integrity`
    /// kernel's verdict, not this one's.
    pub const fn source_bar_count(&self) -> u32 {
        self.source_bar_count
    }
    /// How many source bars inside this bucket's span the session policy
    /// **refused**. Positive alongside `source_bar_count` marks a mixed-session
    /// bucket — e.g. an H1 bucket straddling the KR 15:20 closing auction under
    /// [`SessionPolicy::RegularOnly`] — which is the difference between "the
    /// feed was thin" and "the policy cut it".
    pub const fn excluded_by_policy(&self) -> u32 {
        self.excluded_by_policy
    }
    /// Bucket width in minutes. For a calendar-bounded bar
    /// ([`resample_sessions`]) the length of its [`SessionInterval`] — a
    /// weekly bar spans the nights between its sessions too.
    pub const fn period_minutes(&self) -> u32 {
        self.period_minutes
    }
    /// Finalized-bar revision. Always `0` here: this kernel finalizes a bucket
    /// once and never re-issues it. Re-aggregation after a late correction
    /// (revision > 0) is the live roll-up's contract — the tick aggregator for
    /// `S1`/`M1`, the host's bar lanes above that.
    pub const fn revision(&self) -> u32 {
        self.revision
    }
}

/// [`resample`]'s result: the finalized bars plus what the policy cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resampled {
    bars: Vec<ResampledBar>,
    excluded_by_policy: u32,
}

impl Resampled {
    /// Finalized bars, ascending.
    pub fn bars(&self) -> &[ResampledBar] {
        &self.bars
    }

    /// Takes the finalized bars.
    pub fn into_bars(self) -> Vec<ResampledBar> {
        self.bars
    }

    /// Every source bar the session policy refused across the whole tape —
    /// including bars in buckets that emitted nothing and in the trailing bucket
    /// that is still forming. A bucket that vanished entirely because the policy
    /// excluded all of its members is visible here and nowhere else.
    pub const fn excluded_by_policy(&self) -> u32 {
        self.excluded_by_policy
    }
}

/// Validated form of a [`ResampleSpec`].
#[derive(Clone, Copy, Debug)]
struct Plan {
    period_ns: i64,
    period_minutes: u32,
    anchor_offset_ns: i64,
    tz_offset_ns: i64,
    grace_ns: i64,
    label: BarLabel,
    session_policy: SessionPolicy,
    session: SessionContext,
    tz: Tz,
}

impl Plan {
    fn new(spec: &ResampleSpec) -> Result<Plan, KernelError> {
        if !matches!(spec.source_tf, Timeframe::S1 | Timeframe::M1) {
            return Err(KernelError::InvalidParameter {
                name: "source_tf",
                reason: format!(
                    "only S1 and M1 source bars are supported, got {}",
                    spec.source_tf
                ),
            });
        }
        // S1/M1 is already guaranteed above; the lookup stays the single source
        // of the source width so the two cannot drift apart.
        let source_ns =
            fixed_width_ns(spec.source_tf).ok_or_else(|| KernelError::InvalidParameter {
                name: "source_tf",
                reason: format!("{} has no fixed width", spec.source_tf),
            })?;
        let target_minutes =
            timeframe_minutes(spec.target_tf).ok_or_else(|| KernelError::InvalidParameter {
                name: "target_tf",
                reason: format!(
                    "{} has no fixed minute width; daily/weekly aggregation is \
                     resample_sessions'",
                    spec.target_tf
                ),
            })?;
        let period_ns = i64::from(target_minutes)
            .checked_mul(NS_PER_MINUTE)
            .ok_or(KernelError::Overflow)?;
        if period_ns <= source_ns {
            return Err(KernelError::InvalidParameter {
                name: "target_tf",
                reason: format!(
                    "target {} must be wider than source {}",
                    spec.target_tf, spec.source_tf
                ),
            });
        }
        if spec.interval_closed == IntervalClosed::Right {
            return Err(KernelError::InvalidParameter {
                name: "interval_closed",
                reason: "right-closed intervals are not implemented in this slice".to_string(),
            });
        }
        if spec.session_anchor_offset_ns < 0 || spec.session_anchor_offset_ns >= NS_PER_DAY {
            return Err(KernelError::InvalidParameter {
                name: "session_anchor_offset_ns",
                reason: format!(
                    "session open must fall inside the local day [0, {NS_PER_DAY}), got {}",
                    spec.session_anchor_offset_ns
                ),
            });
        }
        // The grid is anchored on the market's own regular open, so the bucket
        // edges and the session states that filter them come from one table.
        spec.session.hours().validate()?;
        let market_anchor_ns =
            i64::from(spec.session.hours().regular_open.minutes_since_midnight()) * NS_PER_MINUTE;
        if spec.session_anchor_offset_ns != market_anchor_ns {
            return Err(KernelError::InvalidParameter {
                name: "session_anchor_offset_ns",
                reason: format!(
                    "{} opens its regular session at {market_anchor_ns} ns after local midnight, \
                     but the spec anchors the grid at {}",
                    spec.session.market, spec.session_anchor_offset_ns
                ),
            });
        }
        if spec.tz_offset_ns <= -NS_PER_DAY || spec.tz_offset_ns >= NS_PER_DAY {
            return Err(KernelError::InvalidParameter {
                name: "tz_offset_ns",
                reason: format!(
                    "exchange UTC offset must be inside (-24h, +24h), got {}",
                    spec.tz_offset_ns
                ),
            });
        }
        if spec.late_tick_grace_ns < 0 {
            return Err(KernelError::InvalidParameter {
                name: "late_tick_grace_ns",
                reason: format!(
                    "grace must be non-negative, got {}",
                    spec.late_tick_grace_ns
                ),
            });
        }
        Ok(Plan {
            period_ns,
            period_minutes: target_minutes,
            anchor_offset_ns: spec.session_anchor_offset_ns,
            tz_offset_ns: spec.tz_offset_ns,
            grace_ns: spec.late_tick_grace_ns,
            label: spec.label,
            session_policy: spec.session_policy,
            session: spec.session,
            tz: market_tz(spec.session.market),
        })
    }

    /// Bucket a timestamp falls in.
    ///
    /// Trading day = the exchange-local calendar day, found with integer ns
    /// arithmetic only (`floor((ts + tz_offset) / 86_400e9)`); the bucket index
    /// is `floor((ts - session_anchor) / period)`, which is negative for
    /// pre-open bars and therefore keeps them in their own bucket instead of
    /// merging them into the opening one.
    fn bucket_of(&self, ts_ns: i64) -> Result<BucketKey, KernelError> {
        let local_ns = ts_ns
            .checked_add(self.tz_offset_ns)
            .ok_or(KernelError::Overflow)?;
        let day_index = local_ns.div_euclid(NS_PER_DAY);
        let anchor_ns = day_index
            .checked_mul(NS_PER_DAY)
            .ok_or(KernelError::Overflow)?
            .checked_sub(self.tz_offset_ns)
            .ok_or(KernelError::Overflow)?
            .checked_add(self.anchor_offset_ns)
            .ok_or(KernelError::Overflow)?;
        let delta_ns = ts_ns.checked_sub(anchor_ns).ok_or(KernelError::Overflow)?;
        let idx = delta_ns.div_euclid(self.period_ns);
        let start_ns = idx
            .checked_mul(self.period_ns)
            .ok_or(KernelError::Overflow)?
            .checked_add(anchor_ns)
            .ok_or(KernelError::Overflow)?;
        let end_ns = start_ns
            .checked_add(self.period_ns)
            .ok_or(KernelError::Overflow)?;
        Ok(BucketKey {
            day_index,
            idx,
            start_ns,
            end_ns,
        })
    }

    /// Session state of a bar's instant, per the market's table.
    ///
    /// The declared exchange offset is verified against the zone's true offset
    /// at that instant first: a fixed `tz_offset_ns` that disagrees with the
    /// IANA table means the caller has mixed sessions across a DST transition
    /// (or named the wrong zone), and every bucket boundary derived from it
    /// would be wrong by an hour. That is an error, never a shifted bar.
    fn session_state_of(&self, ts_ns: i64) -> Result<SessionState, KernelError> {
        let zoned = local_datetime(ts_ns, self.tz);
        let true_offset_ns = i64::from(zoned.offset().fix().local_minus_utc()) * NS_PER_SECOND;
        if true_offset_ns != self.tz_offset_ns {
            return Err(KernelError::InvalidParameter {
                name: "tz_offset_ns",
                reason: format!(
                    "{} is {true_offset_ns} ns from UTC at ts_ns {ts_ns}, but the spec declares \
                     {}; resample one session per call",
                    self.session.market, self.tz_offset_ns
                ),
            });
        }
        Ok(self.session.state_at(local_minute(ts_ns, self.tz)))
    }

    /// Does the policy admit the bar printed at `ts_ns`?
    fn admits(&self, ts_ns: i64) -> Result<bool, KernelError> {
        Ok(self.session_policy.admits(self.session_state_of(ts_ns)?))
    }
}

/// Bucket identity = (trading day, index within that day's session grid).
///
/// Keying on the pair rather than on `start_ns` alone is what the Python
/// docstring means by "multi-day input is not merged into one bucket"; the two
/// instants are derived from the pair and carried along for convenience.
///
/// A calendar-bounded bucket ([`resample_sessions`]) is its
/// [`SessionInterval`] and nothing else: `day_index` and `idx` stay `0`, and
/// the two instants — disjoint for any two intervals — carry the identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BucketKey {
    day_index: i64,
    idx: i64,
    start_ns: i64,
    end_ns: i64,
}

/// OHLCV aggregate of the bars a bucket has admitted so far.
#[derive(Clone, Copy, Debug)]
struct Agg {
    open: Price,
    high: Price,
    low: Price,
    close: Price,
    volume: i64,
    turnover: Option<i64>,
    count: u32,
}

/// In-progress bucket: its identity, what it admitted, what the policy cut.
///
/// `agg` is `None` until the first **admitted** bar: a bucket whose members were
/// all refused has no OHLCV to invent, so it emits nothing and survives only as
/// its `excluded` count.
#[derive(Clone, Copy, Debug)]
struct Acc {
    key: BucketKey,
    agg: Option<Agg>,
    excluded: u32,
}

impl Acc {
    const fn new(key: BucketKey) -> Acc {
        Acc {
            key,
            agg: None,
            excluded: 0,
        }
    }

    /// Folds `bar` in, or records it as policy-excluded.
    fn absorb(&mut self, bar: &Bar, admitted: bool) -> Result<(), KernelError> {
        if !admitted {
            self.excluded = self.excluded.checked_add(1).ok_or(KernelError::Overflow)?;
            return Ok(());
        }
        let Some(agg) = self.agg.as_mut() else {
            self.agg = Some(Agg {
                open: bar.open(),
                high: bar.high(),
                low: bar.low(),
                close: bar.close(),
                volume: bar.volume(),
                turnover: bar.turnover(),
                count: 1,
            });
            return Ok(());
        };
        // One scale across the series is guaranteed by `check_series`, so raw
        // comparison is a comparison of the same unit.
        if bar.high().raw() > agg.high.raw() {
            agg.high = bar.high();
        }
        if bar.low().raw() < agg.low.raw() {
            agg.low = bar.low();
        }
        agg.close = bar.close();
        agg.volume = agg
            .volume
            .checked_add(bar.volume())
            .ok_or(KernelError::Overflow)?;
        // Absent stays absent: a bucket's turnover is the sum only when every
        // member reported one. A partial sum would understate the bucket and
        // read as a real number downstream.
        agg.turnover = match (agg.turnover, bar.turnover()) {
            (Some(acc), Some(add)) => Some(acc.checked_add(add).ok_or(KernelError::Overflow)?),
            _ => None,
        };
        agg.count = agg.count.checked_add(1).ok_or(KernelError::Overflow)?;
        Ok(())
    }

    /// The finalized bar, or `None` when the policy admitted no member.
    fn finish(
        self,
        label: BarLabel,
        period_minutes: u32,
    ) -> Result<Option<ResampledBar>, KernelError> {
        let Some(agg) = self.agg else {
            return Ok(None);
        };
        let ts_ns = match label {
            BarLabel::Start => self.key.start_ns,
            BarLabel::End => self.key.end_ns,
        };
        let bar = Bar::with_turnover(
            ts_ns,
            agg.open,
            agg.high,
            agg.low,
            agg.close,
            agg.volume,
            agg.turnover,
        )?;
        Ok(Some(ResampledBar {
            bar,
            source_bar_count: agg.count,
            excluded_by_policy: self.excluded,
            period_minutes,
            revision: 0,
        }))
    }
}

/// Folds `bar` into the last bucket when it has `key`, else opens a new one.
///
/// Input is strictly ascending, so bucket keys are non-decreasing: a bar either
/// extends the open bucket or starts a later one.
fn absorb_into(
    buckets: &mut Vec<Acc>,
    key: BucketKey,
    bar: &Bar,
    admitted: bool,
) -> Result<(), KernelError> {
    match buckets.last_mut() {
        Some(acc) if acc.key == key => acc.absorb(bar, admitted),
        _ => {
            let mut acc = Acc::new(key);
            acc.absorb(bar, admitted)?;
            buckets.push(acc);
            Ok(())
        }
    }
}

/// `witness_ns` may not precede the tape's own last bar: the tape itself has
/// witnessed that instant, and an earlier "witness" would contradict it.
fn check_witness(bars: &[Bar], witness_ns: i64) -> Result<(), KernelError> {
    if let Some(last) = bars.last()
        && witness_ns < last.ts_ns()
    {
        return Err(KernelError::InvalidParameter {
            name: "witness_ns",
            reason: format!(
                "the tape already witnesses {}, a later instant than {witness_ns}",
                last.ts_ns()
            ),
        });
    }
    Ok(())
}

/// Aggregates minute bars onto `spec.target_tf`, emitting **finalized buckets
/// only**, in ascending time order.
///
/// `bars` must be strictly ascending by `ts_ns` and share one price scale
/// ([`check_series`]). Unlike the Python original, this function does **not**
/// sort a copy of its input: a hidden `O(n log n)` per call is not free at
/// universe scale, and an out-of-order or duplicated timestamp is a data defect
/// the caller should see ([`KernelError::UnorderedBars`]) rather than have
/// quietly repaired.
///
/// Each source bar is classified by `spec.session`'s market table and kept only
/// if `spec.session_policy` admits that state — before any bucket is emitted, so
/// no pre/after-hours print can reach a strategy through a bar the policy did
/// not ask for. Refused bars are counted
/// ([`Resampled::excluded_by_policy`], [`ResampledBar::excluded_by_policy`]),
/// never zero-filled.
///
/// The completion witness is the tape's last bar (module doc, "Look-ahead
/// safety"). Empty input yields an empty result. An invalid spec is an error
/// even when there are no bars, matching the Python original's parameter check.
pub fn resample(bars: &[Bar], spec: &ResampleSpec) -> Result<Resampled, KernelError> {
    let plan = Plan::new(spec)?;
    check_series(bars)?;
    match bars.last() {
        // Completion witness: the latest observed bar, never the wall clock.
        // Policy does not move it — see the module's look-ahead note.
        Some(last) => aggregate(bars, &plan, last.ts_ns()),
        None => Ok(Resampled {
            bars: Vec::new(),
            excluded_by_policy: 0,
        }),
    }
}

/// [`resample`] with the completion witness stated by the caller: `witness_ns`
/// is the start of a later source bar the caller has observed and not handed
/// over (module doc, "Look-ahead safety"). A bucket is final when
/// `end + late_tick_grace_ns <= witness_ns`.
///
/// Every other rule is [`resample`]'s. A witness before the tape's last bar is
/// refused (`witness_ns`); empty input yields an empty result.
pub fn resample_until(
    bars: &[Bar],
    spec: &ResampleSpec,
    witness_ns: i64,
) -> Result<Resampled, KernelError> {
    let plan = Plan::new(spec)?;
    check_series(bars)?;
    check_witness(bars, witness_ns)?;
    aggregate(bars, &plan, witness_ns)
}

/// The fixed-grid aggregation behind [`resample`] and [`resample_until`].
fn aggregate(bars: &[Bar], plan: &Plan, witness_ns: i64) -> Result<Resampled, KernelError> {
    let mut buckets: Vec<Acc> = Vec::new();
    let mut excluded_by_policy: u32 = 0;
    for bar in bars {
        // Bucket arithmetic first: an unrepresentable timestamp is a hard error,
        // not a bar quietly reclassified out of the tape.
        let key = plan.bucket_of(bar.ts_ns())?;
        let admitted = plan.admits(bar.ts_ns())?;
        if !admitted {
            excluded_by_policy = excluded_by_policy
                .checked_add(1)
                .ok_or(KernelError::Overflow)?;
        }
        absorb_into(&mut buckets, key, bar, admitted)?;
    }

    let mut out = Vec::with_capacity(buckets.len());
    for acc in buckets {
        let final_at_ns = acc
            .key
            .end_ns
            .checked_add(plan.grace_ns)
            .ok_or(KernelError::Overflow)?;
        if witness_ns < final_at_ns {
            continue; // still forming (or not yet witnessed past its end)
        }
        if let Some(bar) = acc.finish(plan.label, plan.period_minutes)? {
            out.push(bar);
        }
    }
    Ok(Resampled {
        bars: out,
        excluded_by_policy,
    })
}

// ── calendar-bounded bars (D1, W1) ───────────────────────────────────────────

/// A calendar-bounded bar interval, `[start_ns, end_ns)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionInterval {
    /// Regular-session open of the first trading day inside the interval: the
    /// bar's [`BarLabel::Start`] stamp, and the instant a lake `D1` row carries.
    pub start_ns: i64,
    /// Session completion of the last trading day
    /// (dated calendar hours, early close included): the exclusive end,
    /// and a bar fact's `occurred_at`.
    pub end_ns: i64,
    /// First trading day inside the interval.
    pub first_day: NaiveDate,
    /// Last trading day inside the interval.
    pub last_day: NaiveDate,
}

/// The `D1` or `W1` interval of the exchange-local date `date` on `calendar`.
///
/// * `D1` — the day itself. `Ok(None)` when it is closed.
/// * `W1` — the ISO week (Monday to Sunday) containing `date`, from the open of
///   its first trading day to the completion of its last. `Ok(None)` when the
///   week has no trading day. Every day of the week needs a verdict: one
///   unknown day could move either end, so it makes the whole week unknown.
///
/// Unknown is [`KernelError::CalendarUnknown`], never closed. Any other
/// timeframe is refused (`target_tf`): a fixed-width bar is [`resample`]'s.
pub fn session_interval(
    target_tf: Timeframe,
    calendar: &dyn MarketCalendar,
    date: NaiveDate,
) -> Result<Option<SessionInterval>, KernelError> {
    let (first_day, last_day) = match target_tf {
        Timeframe::D1 => {
            if !open_verdict(calendar, date)? {
                return Ok(None);
            }
            (date, date)
        }
        Timeframe::W1 => {
            let days_in = u64::from(date.weekday().num_days_from_monday());
            let monday = date
                .checked_sub_days(Days::new(days_in))
                .ok_or_else(|| out_of_range(date))?;
            let mut open = Vec::with_capacity(7);
            for offset in 0..7 {
                let day = monday
                    .checked_add_days(Days::new(offset))
                    .ok_or_else(|| out_of_range(date))?;
                if open_verdict(calendar, day)? {
                    open.push(day);
                }
            }
            match (open.first(), open.last()) {
                (Some(first), Some(last)) => (*first, *last),
                _ => return Ok(None),
            }
        }
        other => {
            return Err(KernelError::InvalidParameter {
                name: "target_tf",
                reason: format!("{other} has a fixed width; resample aggregates it"),
            });
        }
    };
    let market = calendar.market();
    let start_ns = local_instant(
        market,
        first_day,
        calendar.session_hours(first_day)?.regular_open,
    )?;
    let last_close = calendar.session_hours(last_day)?.session_complete;
    let end_ns = local_instant(market, last_day, last_close)?;
    Ok(Some(SessionInterval {
        start_ns,
        end_ns,
        first_day,
        last_day,
    }))
}

/// Parameters of calendar-bounded resampling ([`resample_sessions`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionResampleSpec {
    /// Grid of the input bars: `S1` or `M1`, and also `D1` for a `W1` target.
    pub source_tf: Timeframe,
    /// `D1` or `W1`.
    pub target_tf: Timeframe,
    /// Which session states may enter a bar. [`SessionPolicy::RegularOnly`]
    /// only: the interval runs from the regular open to the session's
    /// completion, and continuous matching is the one state that lies inside
    /// it on both markets — a KR opening-auction print (08:50) precedes the
    /// bar's own start, and the KR closing window runs past 15:30.
    pub session_policy: SessionPolicy,
}

impl SessionResampleSpec {
    /// Checks the spec on its own. [`resample_sessions`] runs this first.
    pub fn validate(&self) -> Result<(), KernelError> {
        let sources: &[Timeframe] = match self.target_tf {
            Timeframe::D1 => &[Timeframe::S1, Timeframe::M1],
            Timeframe::W1 => &[Timeframe::S1, Timeframe::M1, Timeframe::D1],
            other => {
                return Err(KernelError::InvalidParameter {
                    name: "target_tf",
                    reason: format!("{other} is not calendar-bounded; resample aggregates it"),
                });
            }
        };
        if !sources.contains(&self.source_tf) {
            return Err(KernelError::InvalidParameter {
                name: "source_tf",
                reason: format!(
                    "{} cannot be aggregated onto {}",
                    self.source_tf, self.target_tf
                ),
            });
        }
        if self.session_policy != SessionPolicy::RegularOnly {
            return Err(KernelError::InvalidParameter {
                name: "session_policy",
                reason: "a calendar-bounded bar spans regular open to session completion; only \
                         RegularOnly admits nothing outside that interval"
                    .to_string(),
            });
        }
        Ok(())
    }
}

/// One exchange-local date's calendar facts, as [`resample_sessions`] reads them.
#[derive(Clone, Copy)]
struct DayFacts {
    date: NaiveDate,
    open: bool,
    hours: crate::calendar::SessionHours,
    interval: Option<SessionInterval>,
}

/// Aggregates `bars` onto `D1` or `W1` intervals ([`session_interval`]),
/// emitting the buckets whose `end_ns <= witness_ns`, in ascending order.
///
/// The same OHLCV rule as [`resample`]: strictly ascending bars of one price
/// scale, each classified by `calendar`'s verdict for its own date and the
/// market's session table, refused bars counted — in the bucket whose interval
/// holds them, and in [`Resampled::excluded_by_policy`] always — never folded
/// in. The label is the interval start, the width the interval's length.
/// There is no grace: `witness_ns` is the start of a later source bar the
/// caller observed, at or after the tape's last (`witness_ns`).
///
/// A date `calendar` does not know is [`KernelError::CalendarUnknown`] for the
/// whole call.
pub fn resample_sessions(
    bars: &[Bar],
    spec: &SessionResampleSpec,
    calendar: &dyn MarketCalendar,
    witness_ns: i64,
) -> Result<Resampled, KernelError> {
    spec.validate()?;
    check_series(bars)?;
    check_witness(bars, witness_ns)?;
    let market = calendar.market();
    let tz = market_tz(market);
    let mut buckets: Vec<Acc> = Vec::new();
    let mut excluded_by_policy: u32 = 0;
    // Bars ascend, so their dates never decrease: one cached day is enough.
    let mut day: Option<DayFacts> = None;
    for bar in bars {
        let date = local_datetime(bar.ts_ns(), tz).date_naive();
        let facts = match day {
            Some(facts) if facts.date == date => facts,
            _ => {
                let open = open_verdict(calendar, date)?;
                let facts = DayFacts {
                    date,
                    open,
                    hours: calendar.session_hours(date)?,
                    interval: if open {
                        session_interval(spec.target_tf, calendar, date)?
                    } else {
                        None
                    },
                };
                day = Some(facts);
                facts
            }
        };
        let state = if facts.open {
            facts.hours.state_at(local_minute(bar.ts_ns(), tz))
        } else {
            SessionState::Closed
        };
        let admitted = spec.session_policy.admits(state);
        let inside = facts
            .interval
            .filter(|interval| interval.start_ns <= bar.ts_ns() && bar.ts_ns() < interval.end_ns);
        if !admitted {
            excluded_by_policy = excluded_by_policy
                .checked_add(1)
                .ok_or(KernelError::Overflow)?;
        }
        match inside {
            Some(interval) => absorb_into(&mut buckets, calendar_key(interval), bar, admitted)?,
            // Refused and outside every interval: counted above, nothing to hold it.
            None if !admitted => {}
            // Unreachable under RegularOnly (continuous matching lies inside its
            // own day's interval on both markets); refused rather than guessed.
            None => {
                return Err(KernelError::InvalidParameter {
                    name: "bars",
                    reason: format!(
                        "the bar at {} is in session but outside its day's interval",
                        bar.ts_ns()
                    ),
                });
            }
        }
    }

    let mut out = Vec::with_capacity(buckets.len());
    for acc in buckets {
        if witness_ns < acc.key.end_ns {
            continue; // the interval has not been witnessed past its end
        }
        let length = acc
            .key
            .end_ns
            .checked_sub(acc.key.start_ns)
            .ok_or(KernelError::Overflow)?;
        let period_minutes =
            u32::try_from(length / NS_PER_MINUTE).map_err(|_| KernelError::Overflow)?;
        if let Some(bar) = acc.finish(BarLabel::Start, period_minutes)? {
            out.push(bar);
        }
    }
    Ok(Resampled {
        bars: out,
        excluded_by_policy,
    })
}

/// Does `policy` admit a bar printed at `ts_ns` — the check [`resample`] and
/// [`resample_sessions`] apply to every bar: the session state of its local
/// minute on `calendar`'s dated hours (`Closed` on a day the calendar closes).
/// For a caller that holds a bucket's members itself (the live bar lanes) and
/// must tell which of them the aggregate holds. A date `calendar` does not
/// know is [`KernelError::CalendarUnknown`].
pub fn policy_admits(
    policy: SessionPolicy,
    calendar: &dyn MarketCalendar,
    ts_ns: i64,
) -> Result<bool, KernelError> {
    let tz = market_tz(calendar.market());
    let date = local_datetime(ts_ns, tz).date_naive();
    let state = if open_verdict(calendar, date)? {
        calendar
            .session_hours(date)?
            .state_at(local_minute(ts_ns, tz))
    } else {
        SessionState::Closed
    };
    Ok(policy.admits(state))
}

const fn calendar_key(interval: SessionInterval) -> BucketKey {
    BucketKey {
        day_index: 0,
        idx: 0,
        start_ns: interval.start_ns,
        end_ns: interval.end_ns,
    }
}

/// `calendar`'s open-day verdict for `date`. Unknown is an error, never closed.
fn open_verdict(calendar: &dyn MarketCalendar, date: NaiveDate) -> Result<bool, KernelError> {
    calendar
        .is_open_day(date)
        .ok_or_else(|| KernelError::CalendarUnknown(date.to_string()))
}

/// Does the open day `date` close early? Asked through
/// [`MarketCalendar::trading_day`] at the day's regular open, the one question
/// every calendar answers with the early-close flag.
fn early_close_on(calendar: &dyn MarketCalendar, date: NaiveDate) -> Result<bool, KernelError> {
    let market = calendar.market();
    let at_ns = local_instant(market, date, regular_open_minute(market))?;
    match calendar.trading_day(at_ns)? {
        Some(day) => Ok(day.early_close),
        None => Err(KernelError::InvalidParameter {
            name: "calendar",
            reason: format!("{date} is an open day and has no trading day"),
        }),
    }
}

/// `date` at the local wall-clock `minute` in `market`'s zone, as UTC ns.
///
/// `single()` refuses an ambiguous or non-existent local time instead of
/// picking one — no session boundary sits on a DST transition, so a `None`
/// means the input is wrong, not that a choice has to be made.
fn local_instant(
    market: MarketId,
    date: NaiveDate,
    minute: LocalMinute,
) -> Result<i64, KernelError> {
    let naive = date
        .and_hms_opt(u32::from(minute.hour()), u32::from(minute.minute()), 0)
        .ok_or_else(|| out_of_range(date))?;
    market_tz(market)
        .from_local_datetime(&naive)
        .single()
        .ok_or_else(|| KernelError::InvalidParameter {
            name: "date",
            reason: format!("{naive} is ambiguous or does not exist in {market}"),
        })?
        .timestamp_nanos_opt()
        .ok_or(KernelError::Overflow)
}

fn out_of_range(date: NaiveDate) -> KernelError {
    KernelError::InvalidParameter {
        name: "date",
        reason: format!("{date} leaves the representable calendar"),
    }
}
