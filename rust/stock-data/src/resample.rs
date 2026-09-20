//! Session-aligned resampling: 1-minute bars -> a wider intraday timeframe.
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

use chrono::Offset;
use chrono_tz::Tz;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series};
use crate::calendar::session::{
    KR_CONTINUOUS_OPEN, LocalMinute, SessionState, US_REGULAR_OPEN, local_datetime, local_minute,
    market_tz, session_state_at,
};
use crate::error::KernelError;

const NS_PER_SECOND: i64 = 1_000_000_000;
const NS_PER_MINUTE: i64 = 60_000_000_000;
const NS_PER_DAY: i64 = 86_400_000_000_000;

/// Fixed minute width of a timeframe, or `None` when it has none.
///
/// `S1` is narrower than this kernel's source grid; `D1`/`W1` have no fixed
/// minute width at all — their boundaries come from the trading calendar
/// (holidays, early closes), so aggregating them is the session/calendar
/// kernel's job, not arithmetic on a minute offset.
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
    /// Grid of the input bars. Only [`Timeframe::M1`] is supported here.
    pub source_tf: Timeframe,
    /// Grid to aggregate onto. Must be wider than `source_tf` and have a fixed
    /// minute width (`M5`/`M15`/`M30`/`H1`).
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
    /// Bucket width in minutes.
    pub const fn period_minutes(&self) -> u32 {
        self.period_minutes
    }
    /// Finalized-bar revision. Always `0` here: this kernel finalizes a bucket
    /// once and never re-issues it. Re-aggregation after a late correction
    /// (revision > 0) is the live aggregator's contract (S8 E).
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
        if spec.source_tf != Timeframe::M1 {
            return Err(KernelError::InvalidParameter {
                name: "source_tf",
                reason: format!(
                    "only M1 source bars are supported in this slice, got {}",
                    spec.source_tf
                ),
            });
        }
        // M1 is already guaranteed above; the lookup stays the single source of
        // the source width so the two cannot drift apart.
        let source_minutes =
            timeframe_minutes(spec.source_tf).ok_or_else(|| KernelError::InvalidParameter {
                name: "source_tf",
                reason: format!("{} has no fixed minute width", spec.source_tf),
            })?;
        let target_minutes =
            timeframe_minutes(spec.target_tf).ok_or_else(|| KernelError::InvalidParameter {
                name: "target_tf",
                reason: format!(
                    "{} has no fixed minute width; daily/weekly aggregation belongs to the \
                     session calendar kernel",
                    spec.target_tf
                ),
            })?;
        if target_minutes <= source_minutes {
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
        let market_anchor_ns =
            i64::from(regular_open_minute(spec.session.market).minutes_since_midnight())
                * NS_PER_MINUTE;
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
        let period_ns = i64::from(target_minutes)
            .checked_mul(NS_PER_MINUTE)
            .ok_or(KernelError::Overflow)?;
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
        Ok(session_state_at(
            self.session.market,
            local_minute(ts_ns, self.tz),
            self.session.is_trading_day,
            self.session.early_close,
        ))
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
    fn finish(self, plan: &Plan) -> Result<Option<ResampledBar>, KernelError> {
        let Some(agg) = self.agg else {
            return Ok(None);
        };
        let ts_ns = match plan.label {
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
            period_minutes: plan.period_minutes,
            revision: 0,
        }))
    }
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
/// Empty input yields an empty result. An invalid spec is an error even when
/// there are no bars, matching the Python original's parameter check.
pub fn resample(bars: &[Bar], spec: &ResampleSpec) -> Result<Resampled, KernelError> {
    let plan = Plan::new(spec)?;
    check_series(bars)?;
    let Some(last) = bars.last() else {
        return Ok(Resampled {
            bars: Vec::new(),
            excluded_by_policy: 0,
        });
    };
    // Completion witness: the latest observed bar, never the wall clock. Policy
    // does not move it — see the module's look-ahead note.
    let witness_ns = last.ts_ns();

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
        // Input is strictly ascending, so bucket keys are non-decreasing: a bar
        // either extends the open bucket or starts a later one.
        match buckets.last_mut() {
            Some(acc) if acc.key == key => acc.absorb(bar, admitted)?,
            _ => {
                let mut acc = Acc::new(key);
                acc.absorb(bar, admitted)?;
                buckets.push(acc);
            }
        }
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
        if let Some(bar) = acc.finish(&plan)? {
            out.push(bar);
        }
    }
    Ok(Resampled {
        bars: out,
        excluded_by_policy,
    })
}
