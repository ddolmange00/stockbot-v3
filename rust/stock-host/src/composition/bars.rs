//! Completed-bar history: the `&[Bar]` series every `stock_data` kernel reads.
//!
//! `TruthView::facts` holds **one fact per capability** (`truth.rs:167`) — the
//! latest observation of the serving provider. That is the right shape for a
//! health verdict and the wrong shape for an indicator: `wilder_atr` takes
//! `&[Bar]` (`stock-data/src/indicators.rs:139`) and a single latest datum can
//! never warm one up. This store is the missing piece: it keeps the completed
//! bars those facts carried, per instrument and timeframe, so the same truth
//! path feeds both.
//!
//! What it refuses to do is as much of the contract as what it keeps:
//!
//! * **no fabricated depth** — a lane short of the requested window answers
//!   [`BarsUnavailable::Warmup`], which carries `MISSING` +
//!   [`MissingReason::Warmup`] (`feature_registry.rs:14`). It never returns a
//!   padded or zero-filled slice.
//! * **no unfinished bar** — a fact that does not carry a whole OHLCV bar is
//!   rejected, and PIT-4 itself proves the interval closed before the decision
//!   (`occurred <= decision`). There is no "partial" state a later fact
//!   completes.
//! * **PIT-4 unchanged** — the three source clocks of the fact are stored as
//!   they arrived; a fact that would be look-ahead at `decision_at_ns` is
//!   refused by [`NormalizedFact::validate`], not clamped.
//! * **deterministic corrections** — a late revision of an interval already
//!   held replaces it only when its `revision` is strictly higher, and the
//!   replacement is written to an audit log ([`BarStore::revisions`]). A
//!   different bar arriving under a revision already stored is refused, exactly
//!   as the lake refuses to overwrite a published revision
//!   (`plan/impl/IMP-50-DATA.md` §9).
//!
//! # Capacity
//!
//! A ring size is not a tuning knob invented here. For each timeframe it is the
//! deepest `min_warmup_bars` any capability pinned to that timeframe declares
//! ([`CapabilityRegistry`], mirrored from `stock_data::feature_registry`), which
//! is exactly the depth the declared consumers need. A timeframe the registry
//! pins nothing for has **no derived capacity**: the caller states one with
//! [`BarStore::with_capacity`] or the store answers
//! [`BarsUnavailable::CapacityUnset`]. Guessing one would be a number with no
//! producer behind it.
//!
//! # Calendar-bounded lanes (`D1`, `W1`)
//!
//! A daily or weekly bar has no fixed width, so its interval start cannot be
//! found by subtraction. With a market's calendar injected
//! ([`BarStore::with_calendar`] — the boot calendar, never a second table) the
//! store reads the interval from `stock_data::resample::session_interval`: a
//! `D1` fact must end at its trading day's session completion (early close
//! included) and a `W1` fact at the completion of its ISO week's last trading
//! day, and the stored bar is labelled at the regular open of the first day in
//! it — the stamp a lake `D1` row carries. A day the calendar does not know is
//! [`BarRejected::CalendarUnknown`], an end that is not such a close
//! [`BarRejected::NotASessionClose`]; neither falls back to anything. Without
//! a calendar the lane stays refused ([`BarRejected::CalendarBoundedTimeframe`])
//! and cannot answer ([`BarsUnavailable::CalendarUnset`]). Capacity, warmup and
//! the revision audit are the fixed-width lanes' own.
//!
//! # Refused sessions (`D1`, `W1`)
//!
//! A lake reader that cannot turn an instrument's daily row into a fact
//! (`lake_daily.rs`, "A refused row") does not fail the read, and it does not
//! leave a silent hole either: a series missing one session inside a return
//! window would bias every realized volatility, ATR and label computed over
//! it. It states the session refused ([`BarStore::refuse_session`]), and from
//! then on the instrument's `D1` lane reads only the bars **after** its
//! newest refused session, and its `W1` lane only the weeks after that
//! session's ISO week (a week rolled up without one of its days is not that
//! week). Every reader of the store — [`BarStore::bars`],
//! [`BarStore::completed`], [`BarStore::completed_len`],
//! [`BarStore::latest_completed`], [`BarStore::input_window`],
//! [`BarStore::input_digest`], [`BarStore::warmup_state`] — sees that
//! suffix, so a window after the refused session reads normally and one that
//! reaches it is short: [`BarStore::bars`] answers
//! [`BarsUnavailable::Refused`] (the instrument, the session and why), never a
//! slice with a hole in it. The bars before the session stay admitted (a
//! restated feed re-delivers them, and a session whose row converts since —
//! a `D1` bar of it admitted at the refused revision or a later one — is no
//! longer refused, so the `D1` bars read again; not the weeks, which were
//! rolled up without it, until a boot rebuilds the store); they are only not
//! read. A refusal changes what the lanes read, so it moves
//! their [`BarStore::generation`].
//!
//! # Holes (`D1`, `W1`)
//!
//! A session the source collected and did not deliver for the instrument —
//! or one whose value the reader could not keep — over a run too short to
//! cut (`lake_daily.rs`, "Holes": a cut would drop the instrument out of
//! every long window for months over one day, review E-X1 / SB-45) is stated
//! a hole ([`BarStore::note_hole`]). No bar is hidden; every `D1` window and
//! every `W1` window whose span holds a hole reads `DEGRADED`
//! ([`BarStore::input_window`]) and names it ([`BarStore::holes_in`]), so a
//! 20-bar mean over 21 sessions is never `HEALTHY`. A `D1` bar of that
//! session admitted since fills the hole. A hole changes what a window
//! states, so it moves the lanes' [`BarStore::generation`].
//!
//! # Derived lanes (`S1` → `M1` → declared timeframes)
//!
//! [`BarLanes`] is the other half of this file: the pure roll-up the runtime
//! composition drives with every drained `OHLCV.S1` fact (`truth.rs`). One set
//! per source route, provider and instrument. `S1` bars aggregate into `M1`,
//! `M1` into every declared `M5`…`H1` and into `D1`, `D1` into `W1` — the
//! minute bar is the one source every wider bar comes from, and every
//! aggregate is `stock_data::resample`'s ([`resample_until`],
//! [`resample_sessions`]), never a second implementation.
//!
//! * **Tape witness.** An interval is final when an `S1` bar starting at or
//!   after its end arrives — the rule `stock_data::resample` states, with no
//!   wall clock. The `S1` tape witnesses every lane directly: an `M15`
//!   interval closes on the first `S1` bar after its end, once its last `M1`
//!   member (closed by that same bar) is in. A bar is therefore never emitted
//!   before its interval closed: its witness began after the end, so its
//!   availability, which the derived bar inherits, is later than that end —
//!   and a `D1`/`W1` bar appears only once the tape, or a session close, has
//!   passed the session's completion.
//! * **Clocks.** `occurred` = the interval end (the close, for an interval
//!   cut at one — "Session close" below); `available` and `ingested` =
//!   the latest of the members' and the witness's own clocks — the instant
//!   every input of the aggregate was knowable, and received. Nothing is read
//!   from the drain's clock, so a replay of the same facts yields the same
//!   derived facts, clocks included.
//! * **Revisions.** A source correction (a higher revision of a member, or a
//!   member that arrives after its interval was finalized) re-derives the
//!   interval; when the aggregate changed it is re-emitted with revision + 1 —
//!   the correction propagates one revision per changed level, so a late `S1`
//!   correction revises its `M1` bar and every wider bar that holds it. A
//!   first member of an interval the tape has already passed (a late tick
//!   into a silent second) finalizes that interval on arrival, as revision 0.
//!   An interval stays correctable while it is the forming one or one of the
//!   last [`REVISABLE_INTERVALS`] finalized; a correction older than that is
//!   [`BarRejected::RevisionWindowClosed`] — reported, never applied, never
//!   silently dropped.
//! * **Session close.** The tape alone leaves a session's last intervals
//!   open until the next session's first bar. A recorded session-close input
//!   (`RuntimeComposition::close_session`) closes them at the session's
//!   completion instead ([`BarLanes::close`]): every interval ending at or
//!   before it is emitted with the close as its witness — `available` = the
//!   close instant, `ingested` = the instant the input was applied — after
//!   the `S1` aggregator's own open second has been flushed into the lanes, so
//!   the session's last second is in its last bars. An interval of a
//!   fixed-width lane that runs past the close — a KR `H1` bar of
//!   `[15:00, 16:00)`, a US one of `[15:30, 16:30)` — is **cut** at the close
//!   when the policy admits nothing between the close and its grid end: no
//!   member that could still arrive would enter it, so it is whole. Its bar
//!   keeps the grid start as its label, ends at the close (`occurred` = the
//!   close, so `occurred <= available` holds) and says so:
//!   [`BarProvenance::session_truncated`], the fact flag [`SESSION_TRUNCATED`].
//!   [`BarStore::admit`] checks the flag against the calendar — the end must
//!   be a session's completion strictly inside a grid interval — and stores
//!   the bar under the grid start. A cut interval is finalized like any
//!   other: a correction re-derives it, still cut, and the next session opens
//!   its own intervals, never this one again. Under a policy that admits
//!   something after the close (after-hours) the interval is not cut and
//!   waits for its own end.
//! * **Scope.** The session policy is the caller's and must be the one the
//!   `S1` bars were aggregated under. `D1`/`W1` take `RegularOnly` only
//!   (`stock_data::resample::SessionResampleSpec`), which makes a derived
//!   daily bar the **continuous-session** aggregate — the closing single-price
//!   auction is not in it. The platform's daily and weekly bars are therefore
//!   the exchange's own (a provider route, the lake `D1` partition); a derived
//!   `D1`/`W1` exists only where a composition explicitly declares it, and
//!   the boot binds `OHLCV.D1`/`W1` to provider routes otherwise.
//!
//! # Minute intake (`M1` → declared timeframes)
//!
//! A composition may take its lanes from a minute tape instead
//! ([`BarLanes::push_minute`], the collector's REST tape `bars_rest`): each
//! `OHLCV.M1` fact is a whole, completed minute and enters the wider lanes as
//! a member directly — the `S1 → M1` lane is not used, and no second is
//! claimed that the tape never had. Its witness is the minute's **end**: a
//! minute bar is only written once its minute is over, so every interval
//! ending at or before that end has all its members (an `M15` closes on its
//! last minute, not a minute later on the next one). Revisions, the
//! correction window and the session close are the `S1` intake's. A minute
//! without a trade has no bar, so an interval whose last minutes were quiet
//! closes on the next minute that traded, or at the session close.
//!
//! # Weekly lane (provider `D1` → `W1`)
//!
//! [`WeeklyLane`] is the one other roll-up: `W1` = `resample_sessions(D1 →
//! W1)` over the exchange's own daily bars (`WAVE4_CONTRACT` C10), per
//! instrument on one provider `D1` route — never from `S1`. It is the derived
//! lanes' machinery ([`DerivedLane`], its revisions and correction window) on
//! a source that has no tape: nothing but daily bars arrives, so a week is
//! witnessed over by the daily bars themselves. A daily bar ending at its ISO
//! week's end — the completion of the week's last trading day on the calendar
//! — is the last member the week can have and closes it on arrival; a daily
//! bar of a later week closes every earlier one (a week whose last trading day
//! printed nothing). Either way the witness is a daily bar the lane holds, so
//! the weekly bar's clocks are its members' latest and a replay of the same
//! daily bars yields the same weekly bars. A week is never emitted before its
//! last trading day's bar — or a later week's — has arrived.
//!
//! A daily bar the lane already took, delivered again — the same session, the
//! same revision, the same values and quality (a restated daily feed taken
//! again from its first fact after a restart re-delivers its two pinned
//! months) — is a duplicate and changes nothing, as it would inside the
//! correction window ([`Interval::upsert`]); so is an older revision of one it
//! took. The lane remembers the identity of every bar it took for
//! [`WEEKLY_SEEN_DAYS`] behind its newest, so a duplicate older than the
//! correction window is still recognised and is not a refusal (2026-10-03: the
//! re-delivered September of a restarted runner's restated feed faulted the
//! `W1` route `PARTIAL_BATCH` once per day older than two weeks, and `W1` read
//! `DEGRADED` until the next week's bar while a first boot read `HEALTHY`). A
//! bar the lane never took, or one that differs, older than the window is
//! still [`BarRejected::RevisionWindowClosed`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::error::KernelError;
use stock_data::feature_registry::MissingReason;
use stock_data::resample::{
    ResampleSpec, SessionPolicy, SessionResampleSpec, fixed_width_ns, policy_admits,
    resample_sessions, resample_until, session_interval,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;
use stock_provider::orchestrator::health::worse_of;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::{CapabilityId, CapabilityRegistry, OHLCV_FAMILY};
use stock_stream::facts::NormalizedFact;

use super::TruthView;

pub(super) mod checkpoint;

/// Finalized intervals a derived lane keeps correctable besides the forming
/// one (module doc, "Derived lanes").
///
/// A source correction reaches the interval its bar belongs to within the
/// source's own late-grace window (seconds for the `S1` aggregator), which is
/// far shorter than one derived interval, so a correction lands in the forming
/// interval or the one finalized just before it. The second slot absorbs the
/// one sequence that pushes it one step further: a correction into an interval
/// that never formed (no bar of its own arrived before a later one did) is
/// finalized on arrival and takes the newest slot.
const REVISABLE_INTERVALS: usize = 2;

/// Calendar days behind its newest daily bar a weekly lane remembers the
/// identity of the bars it took (module doc, "Weekly lane"): a restated daily
/// feed restarts from the first fact of the month before the current one
/// (`runner.rs` `months_of`) — at most 62 days behind its newest bar — and a
/// week more covers a feed opened on the next month's first day.
const WEEKLY_SEEN_DAYS: i64 = 70;

/// Nanoseconds in a calendar day.
const SEEN_DAY_NS: i64 = 86_400_000_000_000;

/// Fields a bar fact must carry, in the spelling `NormalizedFact::from_bar`
/// writes (`stock-stream/src/facts.rs`). `turnover` is deliberately absent:
/// not every provider reports traded value, and absent stays absent.
const REQUIRED_FIELDS: [&str; 5] = ["open", "high", "low", "close", "volume"];
/// Optional traded value.
const TURNOVER: &str = "turnover";

/// The timeframe a capability id names, when it is a bar capability.
///
/// `OHLCV.<TF>` is the only bar family and its member **is** a
/// [`Timeframe::code`] (`stock-strategy/src/registry/capability.rs:58`), so this
/// is the one place the runtime decides whether a fact is a bar at all.
pub fn bar_timeframe(capability: &CapabilityId) -> Option<Timeframe> {
    let (family, member) = capability.split();
    if family != OHLCV_FAMILY {
        return None;
    }
    Timeframe::from_code(member?).ok()
}

/// Width of one bar of `tf`, or `None` when the calendar owns its boundaries.
///
/// `stock_data::resample::fixed_width_ns`: `S1` is one second — the same
/// constant `NormalizedFact::from_bar` adds to reach the interval end — and the
/// minute grid is the resample kernel's. `D1` and `W1` have no fixed width: a
/// holiday or an early close moves their boundaries, so an interval start
/// cannot be derived by subtraction; only an injected calendar answers it
/// (module doc, "Calendar-bounded lanes").
pub const fn interval_ns(tf: Timeframe) -> Option<i64> {
    fixed_width_ns(tf)
}

/// Provenance of one stored bar, carried through from the fact unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarProvenance {
    /// Interval end (the fact's event clock). For a bar cut at a session
    /// close, the close — earlier than the grid's own end.
    pub occurred_at_ns: i64,
    /// Instant the completed bar became knowable.
    pub available_at_ns: i64,
    /// Instant this process received it.
    pub ingested_at_ns: i64,
    /// Correction revision within the interval.
    pub revision: u32,
    /// Quality of the datum the bar came from.
    pub quality: Quality,
    /// The bar was cut at its session's close: its grid interval runs past
    /// the close, and the policy admits nothing between the two (module doc,
    /// "Session close"). The fact carries it as the flag `session_truncated`.
    pub session_truncated: bool,
}

/// The fact flag of a bar cut at its session's close
/// ([`BarProvenance::session_truncated`]), in the same spelling family as the
/// value names above. Written only when true — a bar that ends on its own
/// grid carries no flag, so its fact is unchanged.
const SESSION_TRUNCATED: &str = "session_truncated";

/// Clocks and worst datum quality of a non-empty, explicitly selected bar window.
/// This aggregates the existing whole-bar quality; it does not assert that an
/// unspecified field of a degraded bar is healthy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarInputWindow {
    pub available_at_ns: i64,
    pub ingested_at_ns: i64,
    pub quality: Quality,
}

/// One completed bar with its provenance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompletedBar<'a> {
    /// The bar itself; `Bar::ts_ns` labels the interval **start**.
    pub bar: &'a Bar,
    /// Clocks and revision it was admitted with.
    pub provenance: BarProvenance,
}

/// One superseding correction, kept so a replaced bar stays auditable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevisionRecord {
    /// Instrument whose bar was corrected.
    pub instrument: String,
    /// Timeframe of the corrected bar.
    pub timeframe: Timeframe,
    /// Interval end of the corrected bar.
    pub occurred_at_ns: i64,
    /// Revision that was held.
    pub from_revision: u32,
    /// Revision that replaced it.
    pub to_revision: u32,
    /// Ingest clock of the correcting fact — a stored clock, never a wall read.
    pub observed_at_ns: i64,
}

/// What admitting a fact did to the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admitted {
    /// A new interval was stored (appended, or inserted in order when late).
    Appended,
    /// A held interval was replaced by a strictly higher revision.
    Revised {
        /// Revision that was held.
        from: u32,
        /// Revision now held.
        to: u32,
    },
    /// The same bar again: idempotent, and it does not re-enter history.
    Duplicate,
    /// An older revision of an interval already corrected. Ignored, not stored.
    Superseded {
        /// Revision the store keeps.
        stored: u32,
    },
}

/// Why a fact did not become a stored bar. Every variant leaves history intact.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BarRejected {
    /// The capability is not `OHLCV.<TF>`.
    #[error("{0} is not a bar capability")]
    NotABarCapability(CapabilityId),
    /// `D1`/`W1` without the market's calendar: the trading calendar owns the
    /// interval, not arithmetic, and this store was given none for it.
    #[error("{0} bar boundaries come from the calendar, and none was given for this market")]
    CalendarBoundedTimeframe(Timeframe),
    /// The calendar has no verdict for a date the bar's interval needs.
    #[error("the calendar has no verdict for {0}")]
    CalendarUnknown(String),
    /// A `D1` bar that does not end at its trading day's session completion,
    /// or a `W1` bar that does not end at its ISO week's last one.
    #[error("a {timeframe} bar ending at {occurred_at_ns} does not end at a session close")]
    NotASessionClose {
        /// Timeframe of the bar.
        timeframe: Timeframe,
        /// The end the fact claimed.
        occurred_at_ns: i64,
    },
    /// A derived lane's source bar for an interval older than the lane still
    /// corrects (module doc, "Derived lanes"): reported, not applied.
    #[error(
        "the {timeframe} interval holding the bar ending at {occurred_at_ns} is closed to corrections"
    )]
    RevisionWindowClosed {
        /// Timeframe of the lane that refused it.
        timeframe: Timeframe,
        /// End of the refused source bar.
        occurred_at_ns: i64,
    },
    /// PIT-4 refused the fact at this decision instant.
    #[error("PIT-4 refused the fact: {0}")]
    Pit(String),
    /// The fact does not carry a whole bar.
    #[error("incomplete bar: {0}")]
    Incomplete(String),
    /// The datum itself is not an observation a series may be built from.
    #[error("a {0} datum is not a completed-bar observation")]
    Quality(Quality),
    /// The fact's numbers do not form a bar (inverted, mixed scale, negative).
    #[error("malformed bar: {0}")]
    Malformed(String),
    /// A different bar claims a revision already stored for that interval.
    #[error("revision {revision} of interval {occurred_at_ns} is already stored with other values")]
    RevisionConflict {
        /// Interval end.
        occurred_at_ns: i64,
        /// Disputed revision.
        revision: u32,
    },
    /// The interval is older than everything the lane can still hold.
    #[error("interval {occurred_at_ns} is older than the {capacity}-bar window")]
    LateBeyondWindow {
        /// Interval end.
        occurred_at_ns: i64,
        /// Lane capacity.
        capacity: usize,
    },
    /// No capacity is derived or declared for this timeframe.
    #[error("no capacity is declared for {0}")]
    CapacityUnset(Timeframe),
}

/// Why a requested series cannot be served. Never a shorter slice, never zeros.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BarsUnavailable {
    /// No capacity is derived or declared for this timeframe.
    #[error("no capacity is declared for {0}")]
    CapacityUnset(Timeframe),
    /// A calendar-bounded timeframe in a store given no calendar: its lanes can
    /// never fill, so waiting is not an answer.
    #[error("{0} bars need a market calendar, and this store was given none")]
    CalendarUnset(Timeframe),
    /// A zero-length series is not a question this store answers.
    #[error("a series of zero bars was requested")]
    EmptyWindow,
    /// More bars were asked for than the lane can ever hold.
    #[error("{requested} bars exceed the {capacity}-bar capacity of {timeframe}")]
    BeyondCapacity {
        /// Timeframe asked for.
        timeframe: Timeframe,
        /// Bars asked for.
        requested: usize,
        /// Bars the lane holds at most.
        capacity: usize,
    },
    /// Nothing has ever been observed for this lane.
    #[error("no bar has been observed for {instrument} {timeframe}")]
    NoInput {
        /// Instrument asked for.
        instrument: String,
        /// Timeframe asked for.
        timeframe: Timeframe,
    },
    /// The lane exists but is shorter than the requested window.
    #[error("{have} bars warmed of the {need} requested")]
    Warmup {
        /// Bars held.
        have: usize,
        /// Bars requested.
        need: usize,
    },
    /// The requested window reaches a session of the instrument's daily
    /// series that its reader refused (module doc, "Refused sessions"): the
    /// lane reads only the `have` bars after it.
    #[error(
        "{instrument} {timeframe}: the {session} session was refused ({reason}); {have} bars \
         after it of the {need} requested"
    )]
    Refused {
        /// Instrument asked for.
        instrument: String,
        /// Timeframe asked for.
        timeframe: Timeframe,
        /// The newest refused session.
        session: NaiveDate,
        /// Why its row was refused.
        reason: String,
        /// Bars readable after it.
        have: usize,
        /// Bars requested.
        need: usize,
    },
}

impl BarsUnavailable {
    /// The datum quality a consumer must report. Always `MISSING`: an absent
    /// series is absent, never a degraded number and never a zero.
    pub const fn quality(&self) -> Quality {
        Quality::Missing
    }

    /// Why it is missing, in the [`MissingReason`] vocabulary.
    pub const fn missing_reason(&self) -> MissingReason {
        match self {
            BarsUnavailable::Warmup { .. } => MissingReason::Warmup,
            BarsUnavailable::NoInput { .. } => MissingReason::NoInput,
            BarsUnavailable::CapacityUnset(_)
            | BarsUnavailable::CalendarUnset(_)
            | BarsUnavailable::EmptyWindow
            | BarsUnavailable::BeyondCapacity { .. }
            | BarsUnavailable::Refused { .. } => MissingReason::InputRejected,
        }
    }
}

/// Warmup of one lane against the deepest declared requirement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmupState {
    /// The registry pins no minimum for this timeframe.
    Unpinned {
        /// Bars held.
        have: usize,
    },
    /// Fewer bars than the deepest declared consumer needs.
    Warming {
        /// Bars held.
        have: usize,
        /// Bars the deepest declared consumer needs.
        need: usize,
    },
    /// Enough bars for every declared consumer of this timeframe.
    Ready {
        /// Bars held.
        have: usize,
        /// Bars the deepest declared consumer needs.
        need: usize,
    },
}

impl WarmupState {
    /// `MISSING` while warming — the state a feature datum reports with
    /// [`MissingReason::Warmup`] instead of an early number.
    pub const fn quality(&self) -> Quality {
        match self {
            WarmupState::Warming { .. } => Quality::Missing,
            WarmupState::Unpinned { .. } | WarmupState::Ready { .. } => Quality::Healthy,
        }
    }
}

/// One instrument/timeframe series.
///
/// `bars`, `meta` and `origins` are aligned views of one list, only mutated
/// together by the three methods below, which is what lets [`BarStore::bars`]
/// hand a kernel a contiguous `&[Bar]` without copying or rebuilding it.
#[derive(Debug, Default)]
struct Lane {
    bars: Vec<Bar>,
    meta: Vec<BarProvenance>,
    /// Identity of each admitted fact; no duplicate fact bodies or hex strings.
    origins: Vec<[u8; 32]>,
    /// Changes only when admitted history changes, including an older correction.
    generation: u64,
}

impl Lane {
    /// Position of the interval ending at `end_ns`, or where it would go.
    fn position(&self, end_ns: i64) -> Result<usize, usize> {
        self.meta
            .binary_search_by_key(&end_ns, |m| m.occurred_at_ns)
    }

    fn insert(&mut self, at: usize, bar: Bar, meta: BarProvenance, origin: [u8; 32]) {
        self.bars.insert(at, bar);
        self.meta.insert(at, meta);
        self.origins.insert(at, origin);
    }

    fn replace(&mut self, at: usize, bar: Bar, meta: BarProvenance, origin: [u8; 32]) {
        self.bars[at] = bar;
        self.meta[at] = meta;
        self.origins[at] = origin;
    }

    fn trim_front(&mut self, capacity: usize) {
        if self.bars.len() > capacity {
            let excess = self.bars.len() - capacity;
            self.bars.drain(..excess);
            self.meta.drain(..excess);
            self.origins.drain(..excess);
        }
    }
}

/// A market calendar a store reads calendar-bounded lanes against.
#[derive(Clone)]
struct Calendar(Arc<dyn MarketCalendar + Send + Sync>);

impl core::fmt::Debug for Calendar {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}@{}", self.0.market(), self.0.revision())
    }
}

/// Where a lane's interval start comes from.
enum Boundary {
    /// A fixed width, subtracted from the end.
    Width(i64),
    /// The market's calendar (module doc, "Calendar-bounded lanes").
    Calendar(Calendar),
}

/// Completed-bar history per instrument and timeframe.
///
/// The maps are keyed by [`Timeframe::code`] (and `MarketId::code`) rather than
/// by the enum: `Timeframe` derives `Hash` but not `Ord`
/// (`stock-domain/src/lib.rs` `code_enum!`), and the contract string is the
/// stable key the rest of the platform already uses in partitions, schemas and
/// capability ids.
#[derive(Debug, Default)]
pub struct BarStore {
    capacity: BTreeMap<&'static str, usize>,
    warmup: BTreeMap<&'static str, usize>,
    calendars: BTreeMap<&'static str, Calendar>,
    lanes: BTreeMap<String, BTreeMap<&'static str, Lane>>,
    revisions: VecDeque<RevisionRecord>,
    /// Instrument → its refused daily sessions (module doc, "Refused
    /// sessions").
    refused: BTreeMap<String, Refusals>,
    /// Instrument → its daily holes (module doc, "Holes").
    holes: BTreeMap<String, Holes>,
}

/// One instrument's daily holes (module doc, "Holes").
#[derive(Debug)]
struct Holes {
    /// The instrument's market: its sessions are dated in its local time.
    market: MarketId,
    /// Session → why it is a hole.
    sessions: BTreeMap<NaiveDate, String>,
}

/// One instrument's refused daily sessions (module doc, "Refused sessions").
#[derive(Debug)]
struct Refusals {
    /// The instrument's market: its sessions are dated in its local time.
    market: MarketId,
    /// Session → the refused row's revision and why it was refused: what
    /// the `D1` lane hides.
    sessions: BTreeMap<NaiveDate, (u32, String)>,
    /// The newest session ever refused, with why: what the `W1` lane hides
    /// through its ISO week — kept when the session is released, because a
    /// week rolled up without one of its days stays that week until a boot
    /// rebuilds the store.
    week: (NaiveDate, String),
}

/// The Sunday that ends `day`'s ISO week.
fn iso_week_end(day: NaiveDate) -> NaiveDate {
    day + Duration::days(i64::from(6 - day.weekday().num_days_from_monday()))
}

impl BarStore {
    /// Capacity derived from the capability registry.
    ///
    /// For each timeframe: the deepest `min_warmup_bars` any capability pinned
    /// to it declares. `FEATURE.*` carry the `stock_data::feature_registry`
    /// numbers (`sma_240` = 240, `market_rv20_pctile` = 264, ...), so a `D1`
    /// lane sized from here serves every feature the platform produces.
    /// `OHLCV.*` declare no minimum, which is why a raw bar timeframe needs
    /// [`BarStore::with_capacity`] rather than a number chosen here.
    pub fn from_capabilities(registry: &CapabilityRegistry) -> Self {
        let mut warmup: BTreeMap<&'static str, usize> = BTreeMap::new();
        for spec in registry.specs.values() {
            if let (Some(tf), Some(bars)) = (spec.timeframe, spec.min_warmup_bars) {
                let entry = warmup.entry(tf.code()).or_default();
                *entry = (*entry).max(bars as usize);
            }
        }
        Self {
            capacity: warmup.clone(),
            warmup,
            calendars: BTreeMap::new(),
            lanes: BTreeMap::new(),
            revisions: VecDeque::new(),
            refused: BTreeMap::new(),
            holes: BTreeMap::new(),
        }
    }

    /// Gives the store `calendar` for its market's `D1`/`W1` lanes (module
    /// doc, "Calendar-bounded lanes") — the boot calendar
    /// (`RuntimeComposition::calendar_handle`), so the store and common truth
    /// read one table. A second calendar for the same market is refused: two
    /// tables could disagree about a holiday.
    pub fn with_calendar(
        mut self,
        calendar: Arc<dyn MarketCalendar + Send + Sync>,
    ) -> Result<Self, String> {
        let market = calendar.market();
        if self.calendars.contains_key(market.code()) {
            return Err(format!("{market} already has a calendar"));
        }
        self.calendars.insert(market.code(), Calendar(calendar));
        Ok(self)
    }

    /// States a capacity for a timeframe the registry pins no minimum for.
    ///
    /// A capacity below a derived minimum is refused: it would starve a
    /// consumer the registry says exists. Above it is the caller's to state.
    pub fn with_capacity(mut self, timeframe: Timeframe, bars: usize) -> Result<Self, String> {
        if bars == 0 {
            return Err(format!("{timeframe} capacity must hold at least one bar"));
        }
        if let Some(required) = self.warmup.get(timeframe.code())
            && bars < *required
        {
            return Err(format!(
                "{timeframe} capacity {bars} is below the declared warmup of {required}"
            ));
        }
        self.capacity.insert(timeframe.code(), bars);
        Ok(self)
    }

    /// Bars this store keeps for `timeframe`, when one is derived or declared.
    pub fn capacity(&self, timeframe: Timeframe) -> Option<usize> {
        self.capacity.get(timeframe.code()).copied()
    }

    /// The calendar this store reads `market`'s `D1`/`W1` lanes against
    /// ([`BarStore::with_calendar`] — the boot calendar), or `None` when it
    /// was given none: the one table a consumer of this history measures
    /// session time on, never a second one.
    pub fn calendar(&self, market: MarketId) -> Option<&dyn MarketCalendar> {
        self.calendars
            .get(market.code())
            .map(|calendar| calendar.0.as_ref() as &dyn MarketCalendar)
    }

    /// Admits every bar fact a drained view carries.
    ///
    /// The view's own `decision_at_ns` is the instant the facts are judged at,
    /// so a view and the history behind it always agree on what was knowable.
    /// Non-bar capabilities are skipped, not reported as failures.
    pub fn observe(
        &mut self,
        view: &TruthView,
    ) -> Vec<(CapabilityId, Result<Admitted, BarRejected>)> {
        let mut outcomes = Vec::new();
        for (capability, fact) in &view.facts {
            if bar_timeframe(capability).is_none() {
                continue;
            }
            let outcome = self.admit(capability, fact, view.decision_at_ns);
            outcomes.push((capability.clone(), outcome));
        }
        outcomes
    }

    /// Admits one bar fact.
    pub fn admit(
        &mut self,
        capability: &CapabilityId,
        fact: &NormalizedFact,
        decision_at_ns: i64,
    ) -> Result<Admitted, BarRejected> {
        let timeframe = bar_timeframe(capability)
            .ok_or_else(|| BarRejected::NotABarCapability(capability.clone()))?;
        let boundary = match interval_ns(timeframe) {
            Some(width) => Boundary::Width(width),
            None => Boundary::Calendar(
                self.calendars
                    .get(fact.market.code())
                    .ok_or(BarRejected::CalendarBoundedTimeframe(timeframe))?
                    .clone(),
            ),
        };
        let capacity = self
            .capacity
            .get(timeframe.code())
            .copied()
            .ok_or(BarRejected::CapacityUnset(timeframe))?;
        // The same validation common truth applies, repeated here because this
        // store is also reachable from a replay driver whose rows have not been
        // through `RuntimeComposition::enqueue`.
        fact.validate(decision_at_ns).map_err(BarRejected::Pit)?;
        match fact.quality {
            // A degraded bar is still a bar that closed: the aggregator marks
            // the second degraded when a confirmed outage overlapped it, and
            // dropping it would leave a hole indistinguishable from no-trade.
            Quality::Healthy | Quality::Degraded => {}
            other => return Err(BarRejected::Quality(other)),
        }
        // PIT-4 already proves the interval closed before the decision:
        // `occurred <= available <= ingested <= decision`. A separate
        // "is it finished" check here would be unreachable by construction.
        let end_ns = fact.occurred_at_ns;
        let session_truncated = claims_cut(fact);
        let start_ns = match (boundary, session_truncated) {
            (Boundary::Width(width), false) => end_ns
                .checked_sub(width)
                .ok_or_else(|| BarRejected::Malformed("interval start underflows".into()))?,
            // A cut bar's start is its grid interval's, which only the
            // market's calendar places (module doc, "Session close").
            (Boundary::Width(_), true) => {
                let calendar = self
                    .calendars
                    .get(fact.market.code())
                    .ok_or(BarRejected::CalendarBoundedTimeframe(timeframe))?;
                cut_start(timeframe, calendar.0.as_ref(), end_ns)?
            }
            (Boundary::Calendar(calendar), false) => {
                session_start(timeframe, calendar.0.as_ref(), end_ns)?
            }
            (Boundary::Calendar(_), true) => {
                return Err(BarRejected::Malformed(format!(
                    "a {timeframe} bar ends at a session's own close and is never cut"
                )));
            }
        };
        let bar = build_bar(fact, start_ns)?;
        let meta = BarProvenance {
            occurred_at_ns: end_ns,
            available_at_ns: fact.available_at_ns,
            ingested_at_ns: fact.ingested_at_ns,
            revision: fact.revision,
            quality: fact.quality,
            session_truncated,
        };
        let lane = self
            .lanes
            .entry(fact.instrument.clone())
            .or_default()
            .entry(timeframe.code())
            .or_default();
        let next_generation = lane
            .generation
            .checked_add(1)
            .ok_or_else(|| BarRejected::Malformed("bar lane generation overflows".into()))?;
        let outcome = match lane.position(end_ns) {
            Ok(at) => {
                let held = lane.meta[at];
                if fact.revision < held.revision {
                    return Ok(Admitted::Superseded {
                        stored: held.revision,
                    });
                }
                if fact.revision == held.revision {
                    // A published revision is closed; a decision may already
                    // have read it. Identical values are a retransmit.
                    if lane.bars[at] == bar
                        && held.quality == meta.quality
                        && held.session_truncated == meta.session_truncated
                    {
                        return Ok(Admitted::Duplicate);
                    }
                    return Err(BarRejected::RevisionConflict {
                        occurred_at_ns: end_ns,
                        revision: fact.revision,
                    });
                }
                lane.replace(at, bar, meta, super::identity::fact_digest(fact));
                Admitted::Revised {
                    from: held.revision,
                    to: fact.revision,
                }
            }
            Err(at) => {
                if at == 0 && lane.bars.len() >= capacity {
                    return Err(BarRejected::LateBeyondWindow {
                        occurred_at_ns: end_ns,
                        capacity,
                    });
                }
                lane.insert(at, bar, meta, super::identity::fact_digest(fact));
                lane.trim_front(capacity);
                Admitted::Appended
            }
        };
        lane.generation = next_generation;
        // A converting row of a refused session lifts its refusal (module
        // doc, "Refused sessions").
        if timeframe == Timeframe::D1 {
            self.release_by(&fact.instrument, end_ns, fact.revision);
            self.fill_hole(&fact.instrument, end_ns);
        }
        if let Admitted::Revised { from, to } = outcome {
            // Bounded by the widest lane: a correction log is evidence, not a
            // second unbounded history.
            let bound = self.capacity.values().copied().max().unwrap_or(0);
            self.revisions.push_back(RevisionRecord {
                instrument: fact.instrument.clone(),
                timeframe,
                occurred_at_ns: end_ns,
                from_revision: from,
                to_revision: to,
                observed_at_ns: fact.ingested_at_ns,
            });
            while self.revisions.len() > bound {
                self.revisions.pop_front();
            }
        }
        Ok(outcome)
    }

    /// The last `n` completed bars, oldest first, or why there are none.
    pub fn bars(
        &self,
        instrument: &str,
        timeframe: Timeframe,
        n: usize,
    ) -> Result<&[Bar], BarsUnavailable> {
        let capacity = self
            .capacity
            .get(timeframe.code())
            .copied()
            .ok_or(BarsUnavailable::CapacityUnset(timeframe))?;
        if interval_ns(timeframe).is_none() && self.calendars.is_empty() {
            return Err(BarsUnavailable::CalendarUnset(timeframe));
        }
        if n == 0 {
            return Err(BarsUnavailable::EmptyWindow);
        }
        if n > capacity {
            return Err(BarsUnavailable::BeyondCapacity {
                timeframe,
                requested: n,
                capacity,
            });
        }
        let held = self.readable(instrument, timeframe);
        // The refusal is why the window is short only when it hides a bar the
        // lane holds (or the lane holds none): one older than every held bar
        // is not in any window the lane could serve.
        let hides = held.is_none_or(|(_, from)| from > 0);
        let readable = held.map(|(lane, from)| &lane.bars[from..]);
        let have = readable.map_or(0, <[Bar]>::len);
        if have < n
            && hides
            && let Some((session, reason)) = self.newest_refusal(instrument, timeframe)
        {
            return Err(BarsUnavailable::Refused {
                instrument: instrument.to_string(),
                timeframe,
                session,
                reason: reason.to_string(),
                have,
                need: n,
            });
        }
        let readable = readable.ok_or_else(|| BarsUnavailable::NoInput {
            instrument: instrument.to_string(),
            timeframe,
        })?;
        if have < n {
            return Err(BarsUnavailable::Warmup { have, need: n });
        }
        Ok(&readable[have - n..])
    }

    /// States `session` of `instrument` (of `market`) refused by its daily
    /// reader, for `reason` (module doc, "Refused sessions"): its `D1` lane
    /// reads only the bars after its newest refused session, its `W1` lane
    /// only the weeks after that session's ISO week. `true` when the session
    /// was not refused yet, or for another reason.
    pub fn refuse_session(
        &mut self,
        instrument: &str,
        market: MarketId,
        session: NaiveDate,
        revision: u32,
        reason: &str,
    ) -> bool {
        let refusals = self
            .refused
            .entry(instrument.to_owned())
            .or_insert_with(|| Refusals {
                market,
                sessions: BTreeMap::new(),
                week: (session, reason.to_owned()),
            });
        refusals.market = market;
        if refusals.week.0 <= session {
            refusals.week = (session, reason.to_owned());
        }
        if refusals
            .sessions
            .get(&session)
            .is_some_and(|(held, why)| *held == revision && why == reason)
        {
            return false;
        }
        refusals
            .sessions
            .insert(session, (revision, reason.to_owned()));
        self.touch(instrument);
        true
    }

    /// Withdraws the refusal of the session of `instrument` a `D1` bar of
    /// `revision` ending at `end_ns` was just admitted for, when the refused
    /// row's revision is not newer (module doc, "Refused sessions"): the row
    /// of that session converts now — a rewritten generation — so the lane
    /// reads the bars it hid again. An older revision of a session whose
    /// newer one was refused lifts nothing. The `W1` lane stays as it was:
    /// the weeks through that session's were rolled up without it.
    fn release_by(&mut self, instrument: &str, end_ns: i64, revision: u32) {
        let Some(refusals) = self.refused.get_mut(instrument) else {
            return;
        };
        let session = local_datetime(end_ns, market_tz(refusals.market)).date_naive();
        if refusals
            .sessions
            .get(&session)
            .is_some_and(|(refused, _)| *refused <= revision)
        {
            refusals.sessions.remove(&session);
            self.touch(instrument);
        }
    }

    /// States `session` of `instrument` (of `market`) a hole, for `reason`
    /// (module doc, "Holes"). `true` when it was not one yet, or for another
    /// reason.
    pub fn note_hole(
        &mut self,
        instrument: &str,
        market: MarketId,
        session: NaiveDate,
        reason: &str,
    ) -> bool {
        let holes = self
            .holes
            .entry(instrument.to_owned())
            .or_insert_with(|| Holes {
                market,
                sessions: BTreeMap::new(),
            });
        holes.market = market;
        if holes
            .sessions
            .get(&session)
            .is_some_and(|why| why == reason)
        {
            return false;
        }
        holes.sessions.insert(session, reason.to_owned());
        self.touch(instrument);
        true
    }

    /// A `D1` bar ending at `end_ns` fills the hole of its session.
    fn fill_hole(&mut self, instrument: &str, end_ns: i64) {
        let filled = self.holes.get_mut(instrument).is_some_and(|holes| {
            let session = local_datetime(end_ns, market_tz(holes.market)).date_naive();
            holes.sessions.remove(&session).is_some()
        });
        if filled {
            self.touch(instrument);
        }
    }

    /// The holes of `instrument` inside the span of the readable bars
    /// `range` of a calendar lane (`D1`, `W1`), oldest first, each with why
    /// (module doc, "Holes"); empty for any other lane or none.
    pub fn holes_in(
        &self,
        instrument: &str,
        timeframe: Timeframe,
        range: std::ops::Range<usize>,
    ) -> Vec<(NaiveDate, &str)> {
        if !matches!(timeframe, Timeframe::D1 | Timeframe::W1) {
            return Vec::new();
        }
        let (Some(holes), Some((lane, from))) = (
            self.holes.get(instrument),
            self.readable(instrument, timeframe),
        ) else {
            return Vec::new();
        };
        let (Some(first), Some(last)) = (
            lane.bars.get(from + range.start),
            range
                .end
                .checked_sub(1)
                .and_then(|end| lane.meta.get(from + end)),
        ) else {
            return Vec::new();
        };
        let tz = market_tz(holes.market);
        let start = local_datetime(first.ts_ns(), tz).date_naive();
        let through = local_datetime(last.occurred_at_ns, tz).date_naive();
        if start > through {
            return Vec::new();
        }
        holes
            .sessions
            .range(start..=through)
            .map(|(session, why)| (*session, why.as_str()))
            .collect()
    }

    /// The refused daily sessions of `instrument`, oldest first, each with
    /// why (module doc, "Refused sessions").
    pub fn refused_sessions(&self, instrument: &str) -> impl Iterator<Item = (NaiveDate, &str)> {
        self.refused
            .get(instrument)
            .into_iter()
            .flat_map(|refusals| refusals.sessions.iter())
            .map(|(session, (_, reason))| (*session, reason.as_str()))
    }

    /// The newest refused session of `instrument` the `timeframe` lane hides
    /// bars through (`D1`: the refused sessions; `W1`: the newest ever
    /// refused), with why.
    fn newest_refusal(&self, instrument: &str, timeframe: Timeframe) -> Option<(NaiveDate, &str)> {
        let refusals = self.refused.get(instrument)?;
        match timeframe {
            Timeframe::D1 => refusals
                .sessions
                .last_key_value()
                .map(|(session, (_, reason))| (*session, reason.as_str())),
            Timeframe::W1 => Some((refusals.week.0, refusals.week.1.as_str())),
            _ => None,
        }
    }

    /// A refusal changed what the instrument's calendar lanes read.
    fn touch(&mut self, instrument: &str) {
        if let Some(lanes) = self.lanes.get_mut(instrument) {
            for timeframe in [Timeframe::D1, Timeframe::W1] {
                if let Some(lane) = lanes.get_mut(timeframe.code()) {
                    lane.generation = lane.generation.saturating_add(1);
                }
            }
        }
    }

    /// The lane and the index of its first readable bar (module doc,
    /// "Refused sessions"): every bar of a `D1` lane dated at or before the
    /// newest refused session, every week of a `W1` lane ending in or before
    /// that session's ISO week, is held and not read.
    fn readable(&self, instrument: &str, timeframe: Timeframe) -> Option<(&Lane, usize)> {
        let lane = self.lane(instrument, timeframe)?;
        let Some((session, _)) = self.newest_refusal(instrument, timeframe) else {
            return Some((lane, 0));
        };
        let through = match timeframe {
            Timeframe::W1 => iso_week_end(session),
            _ => session,
        };
        let tz = market_tz(self.refused.get(instrument)?.market);
        let from = lane.meta.partition_point(|meta| {
            local_datetime(meta.occurred_at_ns, tz).date_naive() <= through
        });
        Some((lane, from))
    }

    /// How many completed bars the store holds for `instrument` on
    /// `timeframe` — history admitted by a backfill included — and `0` for a
    /// lane that holds none (or a timeframe the store keeps no lane for).
    ///
    /// The count behind the `OHLCV.<TF>` warmup rule (`WAVE4_CONTRACT` C11):
    /// a bar requirement is warm when this reaches its `warmup_bars`. It never
    /// exceeds the lane's capacity, and it never counts a bar the store
    /// refused, nor one a refused session hides (module doc, "Refused
    /// sessions").
    pub fn completed_len(&self, instrument: &str, timeframe: Timeframe) -> usize {
        self.readable(instrument, timeframe)
            .map_or(0, |(lane, from)| lane.bars.len() - from)
    }

    /// The most recent completed bar of a lane, with its provenance.
    pub fn latest_completed(
        &self,
        instrument: &str,
        timeframe: Timeframe,
    ) -> Option<CompletedBar<'_>> {
        let (lane, from) = self.readable(instrument, timeframe)?;
        Some(CompletedBar {
            bar: lane.bars[from..].last()?,
            provenance: *lane.meta[from..].last()?,
        })
    }

    /// In-memory dependency version; duplicate/superseded facts do not advance it.
    /// Rebuilt from admitted history on boot, never a durable datum revision.
    pub fn generation(&self, instrument: &str, timeframe: Timeframe) -> u64 {
        self.lane(instrument, timeframe)
            .map_or(0, |lane| lane.generation)
    }

    /// Maximum (available, ingested) clocks of the last `count` input bars.
    /// An older revision can be the newest knowledge even when the tail is unchanged.
    pub fn input_clocks(
        &self,
        instrument: &str,
        timeframe: Timeframe,
        count: usize,
    ) -> Option<(i64, i64)> {
        let len = self.completed_len(instrument, timeframe);
        self.input_window(instrument, timeframe, len.saturating_sub(count)..len)
            .map(|window| (window.available_at_ns, window.ingested_at_ns))
    }

    /// Input metadata for `range` in the oldest-first lane. An absent lane,
    /// empty window or out-of-bounds range has no metadata, never Healthy/0.
    /// Callers choose the actual computation window, including an ATR's seed
    /// history or a volume baseline that excludes today's completed bar.
    pub fn input_window(
        &self,
        instrument: &str,
        timeframe: Timeframe,
        range: std::ops::Range<usize>,
    ) -> Option<BarInputWindow> {
        let (lane, from) = self.readable(instrument, timeframe)?;
        let meta = lane.meta[from..].get(range.clone())?;
        let (first, rest) = meta.split_first()?;
        let mut window = rest.iter().fold(
            BarInputWindow {
                available_at_ns: first.available_at_ns,
                ingested_at_ns: first.ingested_at_ns,
                quality: first.quality,
            },
            |window, bar| BarInputWindow {
                available_at_ns: window.available_at_ns.max(bar.available_at_ns),
                ingested_at_ns: window.ingested_at_ns.max(bar.ingested_at_ns),
                quality: worse_of(window.quality, bar.quality),
            },
        );
        // A window over a hole is not whole (module doc, "Holes").
        if !self.holes_in(instrument, timeframe, range).is_empty() {
            window.quality = worse_of(window.quality, Quality::Degraded);
        }
        Some(window)
    }

    /// Ordered identity of the admitted whole facts in the actual read window.
    /// Includes source/route, event, revision, availability, quality and all
    /// supplied datum fields; receipt time is not a correction. Absent, empty
    /// and out-of-bounds windows have no digest. Call only when a computation
    /// is due, not on every unchanged tick or `input_clocks` query.
    ///
    /// This is whole-bar lineage, not a claim of field-level quality or of an
    /// adjustment/source version the input fact never supplied.
    pub fn input_digest(
        &self,
        instrument: &str,
        timeframe: Timeframe,
        range: std::ops::Range<usize>,
    ) -> Option<[u8; 32]> {
        let (lane, from) = self.readable(instrument, timeframe)?;
        let origins = lane.origins[from..].get(range)?;
        if origins.is_empty() {
            return None;
        }
        Some(super::identity::input_digest(
            timeframe.code(),
            origins.iter().copied(),
        ))
    }

    /// Every completed bar of a lane with its provenance, oldest first; empty
    /// for a lane the store holds nothing of. A reader's view (the runner's
    /// display valuation and No-Trade labeller): nothing is copied or changed.
    pub fn completed(
        &self,
        instrument: &str,
        timeframe: Timeframe,
    ) -> impl Iterator<Item = CompletedBar<'_>> {
        self.readable(instrument, timeframe)
            .into_iter()
            .flat_map(|(lane, from)| lane.bars[from..].iter().zip(lane.meta[from..].iter()))
            .map(|(bar, meta)| CompletedBar {
                bar,
                provenance: *meta,
            })
    }

    /// Warmup of one lane against the deepest requirement declared for its
    /// timeframe.
    pub fn warmup_state(&self, instrument: &str, timeframe: Timeframe) -> WarmupState {
        let have = self.completed_len(instrument, timeframe);
        match self.warmup.get(timeframe.code()).copied() {
            None => WarmupState::Unpinned { have },
            Some(need) if have < need => WarmupState::Warming { have, need },
            Some(need) => WarmupState::Ready { have, need },
        }
    }

    fn lane(&self, instrument: &str, timeframe: Timeframe) -> Option<&Lane> {
        self.lanes.get(instrument)?.get(timeframe.code())
    }

    /// Corrections that replaced a stored bar, oldest first.
    pub fn revisions(&self) -> &VecDeque<RevisionRecord> {
        &self.revisions
    }

    /// A store of this one's capacities, warmups and calendars holding nothing: what
    /// another market's history is warmed into beside this store ([`BarStore::absorb`]).
    pub fn empty_like(&self) -> BarStore {
        BarStore {
            capacity: self.capacity.clone(),
            warmup: self.warmup.clone(),
            calendars: self.calendars.clone(),
            ..BarStore::default()
        }
    }

    /// Whether the store holds nothing yet: no lane, correction, refused session or hole.
    pub fn holds_nothing(&self) -> bool {
        self.lanes.is_empty()
            && self.revisions.is_empty()
            && self.refused.is_empty()
            && self.holes.is_empty()
    }

    /// Takes every lane, refused session and hole of `other` — a store made by
    /// [`BarStore::empty_like`] of this one, holding none of this store's instruments — and its
    /// corrections after this store's, bounded as an admission bounds them: the store this one
    /// would be had `other`'s admissions and statements been made here after its own (each one
    /// moves its instrument's state alone, and the corrections are the newest of one log).
    /// Refused, with nothing taken: another configuration, or an instrument both hold.
    pub fn absorb(&mut self, other: BarStore) -> Result<(), String> {
        let same_calendars = self.calendars.len() == other.calendars.len()
            && self.calendars.iter().all(|(market, calendar)| {
                other
                    .calendars
                    .get(market)
                    .is_some_and(|theirs| Arc::ptr_eq(&calendar.0, &theirs.0))
            });
        if self.capacity != other.capacity || self.warmup != other.warmup || !same_calendars {
            return Err("another store's configuration".to_owned());
        }
        let instruments: std::collections::BTreeSet<&String> = other
            .lanes
            .keys()
            .chain(other.refused.keys())
            .chain(other.holes.keys())
            .collect();
        if let Some(both) = instruments.iter().find(|instrument| {
            self.lanes.contains_key(**instrument)
                || self.refused.contains_key(**instrument)
                || self.holes.contains_key(**instrument)
        }) {
            return Err(format!("both stores hold {both}"));
        }
        let BarStore {
            lanes,
            revisions,
            refused,
            holes,
            ..
        } = other;
        self.lanes.extend(lanes);
        self.refused.extend(refused);
        self.holes.extend(holes);
        self.revisions.extend(revisions);
        let bound = self.capacity.values().copied().max().unwrap_or(0);
        while self.revisions.len() > bound {
            self.revisions.pop_front();
        }
        Ok(())
    }
}

/// Rebuilds the bar a fact carries, inverting `NormalizedFact::from_bar`.
///
/// Every geometry rule (`low <= min(open, close)`, one price scale, no negative
/// volume) is `Bar::with_turnover`'s, so there is no second bar validator here.
fn build_bar(fact: &NormalizedFact, start_ns: i64) -> Result<Bar, BarRejected> {
    let missing: Vec<&str> = REQUIRED_FIELDS
        .iter()
        .copied()
        .filter(|field| !fact.values.contains_key(*field))
        .collect();
    if !missing.is_empty() {
        return Err(BarRejected::Incomplete(format!(
            "fact carries no {}",
            missing.join(", ")
        )));
    }
    let price = |field: &str| -> Price { fact.values[field] };
    let count = |field: &str| -> Result<i64, BarRejected> {
        let value = fact.values[field];
        if value.scale() != 0 {
            return Err(BarRejected::Malformed(format!(
                "{field} is a count and must carry scale 0, not {}",
                value.scale()
            )));
        }
        Ok(value.raw())
    };
    let turnover = match fact.values.get(TURNOVER) {
        None => None,
        Some(value) if value.scale() == price("close").scale() => Some(value.raw()),
        Some(value) => {
            return Err(BarRejected::Malformed(format!(
                "turnover scale {} does not match the price scale",
                value.scale()
            )));
        }
    };
    Bar::with_turnover(
        start_ns,
        price("open"),
        price("high"),
        price("low"),
        price("close"),
        count("volume")?,
        turnover,
    )
    .map_err(|error| BarRejected::Malformed(error.to_string()))
}

/// The interval start of a calendar-bounded bar ending at `end_ns` (module doc,
/// "Calendar-bounded lanes"): the end must be the interval's own.
fn session_start(
    timeframe: Timeframe,
    calendar: &dyn MarketCalendar,
    end_ns: i64,
) -> Result<i64, BarRejected> {
    let date = local_datetime(end_ns, market_tz(calendar.market())).date_naive();
    match session_interval(timeframe, calendar, date).map_err(kernel_refusal)? {
        Some(interval) if interval.end_ns == end_ns => Ok(interval.start_ns),
        _ => Err(BarRejected::NotASessionClose {
            timeframe,
            occurred_at_ns: end_ns,
        }),
    }
}

/// Does the fact say its bar was cut at a session close
/// ([`SESSION_TRUNCATED`])?
fn claims_cut(fact: &NormalizedFact) -> bool {
    fact.flags.get(SESSION_TRUNCATED) == Some(&true)
}

/// The interval start of a fixed-width bar cut at a session close ending at
/// `end_ns` (module doc, "Session close"): `end_ns` must be a session's
/// completion on `calendar` and fall strictly inside a grid interval of
/// `timeframe` — a bar ending on its own grid was never cut, and neither is a
/// second, since every close falls on the second grid.
fn cut_start(
    timeframe: Timeframe,
    calendar: &dyn MarketCalendar,
    end_ns: i64,
) -> Result<i64, BarRejected> {
    let never_cut = || {
        BarRejected::Malformed(format!(
            "a {timeframe} bar ending at {end_ns} ends on its own grid and was never cut"
        ))
    };
    if timeframe == Timeframe::S1 {
        return Err(never_cut());
    }
    let date = local_datetime(end_ns, market_tz(calendar.market())).date_naive();
    match session_interval(Timeframe::D1, calendar, date).map_err(kernel_refusal)? {
        Some(day) if day.end_ns == end_ns => {}
        _ => {
            return Err(BarRejected::NotASessionClose {
                timeframe,
                occurred_at_ns: end_ns,
            });
        }
    }
    // The grid does not depend on the policy: every one anchors at the
    // regular open.
    let last_ns = end_ns - 1;
    let (start_ns, grid_end_ns) = ResampleSpec::for_trading_day(
        Timeframe::S1,
        timeframe,
        SessionPolicy::RegularOnly,
        calendar,
        last_ns,
    )
    .and_then(|spec| spec.bucket_bounds(last_ns))
    .map_err(kernel_refusal)?;
    if end_ns >= grid_end_ns {
        return Err(never_cut());
    }
    Ok(start_ns)
}

/// Does `policy` admit any session state in `[from_ns, to_ns)` on `calendar`?
/// A session state holds for a whole local minute, so `from_ns` and every
/// minute start after it are asked; both markets' zones sit on whole-minute
/// offsets, so a UTC minute start is a local one.
fn admits_between(
    policy: SessionPolicy,
    calendar: &dyn MarketCalendar,
    from_ns: i64,
    to_ns: i64,
) -> Result<bool, BarRejected> {
    const NS_PER_MINUTE: i64 = 60_000_000_000;
    let mut at_ns = from_ns;
    while at_ns < to_ns {
        if policy.admits(calendar.session_state(at_ns).map_err(kernel_refusal)?) {
            return Ok(true);
        }
        at_ns = (at_ns.div_euclid(NS_PER_MINUTE) + 1) * NS_PER_MINUTE;
    }
    Ok(false)
}

/// A kernel refusal as a bar refusal. An unknown calendar day stays unknown.
fn kernel_refusal(error: KernelError) -> BarRejected {
    match error {
        KernelError::CalendarUnknown(day) => BarRejected::CalendarUnknown(day),
        other => BarRejected::Malformed(other.to_string()),
    }
}

/// The named values [`build_bar`] reads back — the spelling
/// `NormalizedFact::from_bar` writes.
fn bar_values(bar: &Bar) -> Result<BTreeMap<String, Fixed>, BarRejected> {
    let fixed = |raw: i64, scale: u8| {
        Fixed::new(raw, scale).map_err(|error| BarRejected::Malformed(error.to_string()))
    };
    let [open, high, low, close, volume] = REQUIRED_FIELDS;
    let mut values = BTreeMap::from([
        (open.to_string(), bar.open()),
        (high.to_string(), bar.high()),
        (low.to_string(), bar.low()),
        (close.to_string(), bar.close()),
        (volume.to_string(), fixed(bar.volume(), 0)?),
    ]);
    if let Some(turnover) = bar.turnover() {
        values.insert(TURNOVER.to_string(), fixed(turnover, bar.price_scale())?);
    }
    Ok(values)
}

// ── derived lanes ────────────────────────────────────────────────────────────

/// A completed bar with its provenance, owned: what a derived lane holds as a
/// member and emits as a result.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HeldBar {
    /// The bar, labelled at its interval start.
    pub(super) bar: Bar,
    /// Clocks, revision and quality; `occurred_at_ns` is the interval end.
    pub(super) provenance: BarProvenance,
}

impl HeldBar {
    /// A drained `OHLCV.S1` fact as a lane's source bar. Only a whole bar of a
    /// datum that is an observation (`HEALTHY`, `DEGRADED`) is taken — the
    /// store's own admission rule.
    pub(super) fn from_s1(fact: &NormalizedFact) -> Result<HeldBar, BarRejected> {
        match fact.quality {
            Quality::Healthy | Quality::Degraded => {}
            other => return Err(BarRejected::Quality(other)),
        }
        if claims_cut(fact) {
            return Err(BarRejected::Malformed(
                "an S1 bar ends on its own grid and is never cut".into(),
            ));
        }
        let start_ns = interval_ns(Timeframe::S1)
            .and_then(|width| fact.occurred_at_ns.checked_sub(width))
            .ok_or_else(|| BarRejected::Malformed("interval start underflows".into()))?;
        Ok(HeldBar {
            bar: build_bar(fact, start_ns)?,
            provenance: BarProvenance {
                occurred_at_ns: fact.occurred_at_ns,
                available_at_ns: fact.available_at_ns,
                ingested_at_ns: fact.ingested_at_ns,
                revision: fact.revision,
                quality: fact.quality,
                session_truncated: false,
            },
        })
    }

    /// A drained `OHLCV.M1` fact — the minute tape's completed bar — as a
    /// lane's source bar ("Minute intake"): the store's admission rule, a
    /// minute's width.
    pub(super) fn from_m1(fact: &NormalizedFact) -> Result<HeldBar, BarRejected> {
        match fact.quality {
            Quality::Healthy | Quality::Degraded => {}
            other => return Err(BarRejected::Quality(other)),
        }
        if claims_cut(fact) {
            return Err(BarRejected::Malformed(
                "an M1 tape bar ends on its own grid and is never cut".into(),
            ));
        }
        let start_ns = interval_ns(Timeframe::M1)
            .and_then(|width| fact.occurred_at_ns.checked_sub(width))
            .ok_or_else(|| BarRejected::Malformed("interval start underflows".into()))?;
        Ok(HeldBar {
            bar: build_bar(fact, start_ns)?,
            provenance: BarProvenance {
                occurred_at_ns: fact.occurred_at_ns,
                available_at_ns: fact.available_at_ns,
                ingested_at_ns: fact.ingested_at_ns,
                revision: fact.revision,
                quality: fact.quality,
                session_truncated: false,
            },
        })
    }

    /// A provider `OHLCV.D1` fact as the weekly lane's member ([`WeeklyLane`]):
    /// a whole bar of an observation (`HEALTHY`, `DEGRADED`) ending at its
    /// trading day's session completion on `calendar` — the fact's market's —
    /// and labelled at that day's regular open, exactly as [`BarStore::admit`]
    /// stores a `D1` bar. A day the calendar does not know is
    /// [`BarRejected::CalendarUnknown`], an end that is not a session close
    /// [`BarRejected::NotASessionClose`].
    pub(super) fn from_d1(
        fact: &NormalizedFact,
        calendar: &dyn MarketCalendar,
    ) -> Result<HeldBar, BarRejected> {
        match fact.quality {
            Quality::Healthy | Quality::Degraded => {}
            other => return Err(BarRejected::Quality(other)),
        }
        if claims_cut(fact) {
            return Err(BarRejected::Malformed(
                "a D1 bar ends at a session's own close and is never cut".into(),
            ));
        }
        let start_ns = session_start(Timeframe::D1, calendar, fact.occurred_at_ns)?;
        Ok(HeldBar {
            bar: build_bar(fact, start_ns)?,
            provenance: BarProvenance {
                occurred_at_ns: fact.occurred_at_ns,
                available_at_ns: fact.available_at_ns,
                ingested_at_ns: fact.ingested_at_ns,
                revision: fact.revision,
                quality: fact.quality,
                session_truncated: false,
            },
        })
    }
}

/// The fact of a derived bar: the identity of the source bars it came from —
/// their provider, instrument and market — on the derived `route`, with the
/// derived bar's own clocks, revision, quality and values, and the
/// [`SESSION_TRUNCATED`] flag when it was cut at a session close.
pub(super) fn derived_fact(
    derived: &HeldBar,
    provider: &ProviderId,
    instrument: &str,
    market: MarketId,
    route: &str,
) -> Result<NormalizedFact, BarRejected> {
    let BarProvenance {
        occurred_at_ns,
        available_at_ns,
        ingested_at_ns,
        revision,
        quality,
        session_truncated,
    } = derived.provenance;
    let mut flags = BTreeMap::new();
    if session_truncated {
        flags.insert(SESSION_TRUNCATED.to_string(), true);
    }
    Ok(NormalizedFact {
        provider: provider.clone(),
        route: route.to_string(),
        instrument: instrument.to_string(),
        market,
        occurred_at_ns,
        available_at_ns,
        ingested_at_ns,
        revision,
        quality,
        values: bar_values(&derived.bar)?,
        codes: BTreeMap::new(),
        flags,
    })
}

/// Ascending width, for a stable lane order.
const fn width_rank(tf: Timeframe) -> u8 {
    match tf {
        Timeframe::S1 => 0,
        Timeframe::M1 => 1,
        Timeframe::M5 => 2,
        Timeframe::M15 => 3,
        Timeframe::M30 => 4,
        Timeframe::H1 => 5,
        Timeframe::D1 => 6,
        Timeframe::W1 => 7,
    }
}

/// The timeframes a composition derives and the session policy they are
/// aggregated under (module doc, "Derived lanes").
#[derive(Clone, Debug)]
pub(super) struct LaneSpec {
    declared: Vec<Timeframe>,
    policy: SessionPolicy,
}

impl LaneSpec {
    /// `timeframes` in any order, a repeat counted once. Refused: an empty
    /// list, `S1` (the source itself), and `D1`/`W1` under a policy other than
    /// `RegularOnly`.
    pub(super) fn new(timeframes: &[Timeframe], policy: SessionPolicy) -> Result<LaneSpec, String> {
        let mut declared: Vec<Timeframe> = Vec::new();
        for timeframe in timeframes {
            if !declared.contains(timeframe) {
                declared.push(*timeframe);
            }
        }
        declared.sort_by_key(|timeframe| width_rank(*timeframe));
        if declared.is_empty() {
            return Err("bar lanes need at least one derived timeframe".into());
        }
        if declared.contains(&Timeframe::S1) {
            return Err("S1 is the source every lane derives from, not a derived timeframe".into());
        }
        if declared.contains(&Timeframe::D1) || declared.contains(&Timeframe::W1) {
            SessionResampleSpec {
                source_tf: Timeframe::M1,
                target_tf: Timeframe::D1,
                session_policy: policy,
            }
            .validate()
            .map_err(|error| error.to_string())?;
        }
        Ok(LaneSpec { declared, policy })
    }

    /// The declared timeframes, narrowest first.
    pub(super) fn declared(&self) -> &[Timeframe] {
        &self.declared
    }

    pub(super) fn policy_key(&self) -> Vec<String> {
        checkpoint::policy_key(self.policy)
    }

    /// Is `timeframe` emitted as a fact?
    pub(super) fn declares(&self, timeframe: Timeframe) -> bool {
        self.declared.contains(&timeframe)
    }

    /// The declared timeframes a refusal by the `lane` lane leaves without a
    /// correction: that lane's own and every lane it feeds. `S1` names the
    /// intake, which feeds everything.
    pub(super) fn downstream(&self, lane: Timeframe) -> Vec<Timeframe> {
        self.declared
            .iter()
            .copied()
            .filter(|declared| match lane {
                Timeframe::S1 | Timeframe::M1 => true,
                Timeframe::D1 => matches!(declared, Timeframe::D1 | Timeframe::W1),
                _ => *declared == lane,
            })
            .collect()
    }
}

/// What one source bar did to a set of lanes.
#[derive(Debug, Default)]
pub(super) struct LaneOutput {
    /// Bars emitted — first versions and revisions — narrowest lane first,
    /// including the undeclared intermediates (`M1`, and `D1` under `W1`).
    pub(super) emitted: Vec<(Timeframe, HeldBar)>,
    /// Lanes that refused the bar they were fed, with why.
    pub(super) refused: Vec<(Timeframe, BarRejected)>,
}

impl LaneOutput {
    /// Records one lane's result and hands on what it emitted.
    fn take(
        &mut self,
        lane: Timeframe,
        result: Result<Option<HeldBar>, BarRejected>,
    ) -> Option<HeldBar> {
        match result {
            Ok(Some(bar)) => {
                self.emitted.push((lane, bar));
                Some(bar)
            }
            Ok(None) => None,
            Err(reason) => {
                self.refused.push((lane, reason));
                None
            }
        }
    }
}

/// The derived lanes of one instrument on one source route and provider:
/// `S1 → M1`, `M1 →` each declared `M5`…`H1`, `M1 → D1` and `D1 → W1` when
/// either is declared.
#[derive(Debug)]
pub(super) struct BarLanes {
    minute: DerivedLane,
    wider: Vec<DerivedLane>,
    daily: Option<DerivedLane>,
    weekly: Option<DerivedLane>,
}

impl BarLanes {
    pub(super) fn new(spec: &LaneSpec) -> BarLanes {
        let weekly = spec.declares(Timeframe::W1);
        BarLanes {
            minute: DerivedLane::new(Timeframe::S1, Timeframe::M1),
            wider: spec
                .declared
                .iter()
                .copied()
                .filter(|timeframe| {
                    matches!(
                        timeframe,
                        Timeframe::M5 | Timeframe::M15 | Timeframe::M30 | Timeframe::H1
                    )
                })
                .map(|timeframe| DerivedLane::new(Timeframe::M1, timeframe))
                .collect(),
            daily: (spec.declares(Timeframe::D1) || weekly)
                .then(|| DerivedLane::new(Timeframe::M1, Timeframe::D1)),
            weekly: weekly.then(|| DerivedLane::new(Timeframe::D1, Timeframe::W1)),
        }
    }

    /// Takes one `S1` bar through every lane, under `spec`'s policy and the
    /// market's `calendar`.
    ///
    /// The bar is the tape: each lane first takes what the lane below it just
    /// emitted as members, then is advanced by the bar itself — every interval
    /// ending at or before its start is over, whatever the lane's width. So an
    /// `M15` interval closes on the first `S1` bar after its end, not one
    /// minute later when the next `M1` bar is emitted, and it closes only
    /// after its last `M1` member has been folded in.
    pub(super) fn push(
        &mut self,
        source: HeldBar,
        spec: &LaneSpec,
        calendar: &dyn MarketCalendar,
    ) -> LaneOutput {
        let witness = Witness {
            at_ns: source.bar.ts_ns(),
            provenance: source.provenance,
            session_close: false,
        };
        self.roll(witness, Some(source), spec, calendar)
    }

    /// The session is over at `close_ns` (module doc, "Session close"): every
    /// interval ending at or before it closes and is emitted, with no tape bar
    /// to prove it, and an interval running past it is cut there when nothing
    /// after the close could still enter it. The proof is the close itself —
    /// knowable at `close_ns`, received at `received_ns`, the instant the close
    /// input was applied.
    pub(super) fn close(
        &mut self,
        close_ns: i64,
        received_ns: i64,
        spec: &LaneSpec,
        calendar: &dyn MarketCalendar,
    ) -> LaneOutput {
        let witness = Witness {
            at_ns: close_ns,
            provenance: BarProvenance {
                occurred_at_ns: close_ns,
                available_at_ns: close_ns,
                ingested_at_ns: received_ns,
                revision: 0,
                quality: Quality::Healthy,
                session_truncated: false,
            },
            session_close: true,
        };
        self.roll(witness, None, spec, calendar)
    }

    /// Takes one completed `M1` bar of a minute tape through every lane
    /// above the minute (module doc, "Minute intake"): it is the wider lanes'
    /// member as it is, and its end is the witness that closes them.
    pub(super) fn push_minute(
        &mut self,
        minute: HeldBar,
        spec: &LaneSpec,
        calendar: &dyn MarketCalendar,
    ) -> LaneOutput {
        let witness = Witness {
            at_ns: minute.provenance.occurred_at_ns,
            provenance: minute.provenance,
            session_close: false,
        };
        let mut out = LaneOutput::default();
        self.roll_wider(witness, &[minute], spec, calendar, &mut out);
        out
    }

    /// Advances every lane to the witness — members first, bottom up — and
    /// feeds `member`, when there is one, to the `M1` lane.
    fn roll(
        &mut self,
        witness: Witness,
        member: Option<HeldBar>,
        spec: &LaneSpec,
        calendar: &dyn MarketCalendar,
    ) -> LaneOutput {
        let policy = spec.policy;
        let mut out = LaneOutput::default();
        let mut minutes = Vec::new();
        let closed = self.minute.advance(witness, policy, calendar);
        minutes.extend(out.take(Timeframe::M1, closed));
        if let Some(member) = member {
            let corrected = self.minute.push(member, policy, calendar);
            minutes.extend(out.take(Timeframe::M1, corrected));
        }
        self.roll_wider(witness, &minutes, spec, calendar, &mut out);
        out
    }

    /// The lanes above the minute: `minutes` as members, then the witness.
    fn roll_wider(
        &mut self,
        witness: Witness,
        minutes: &[HeldBar],
        spec: &LaneSpec,
        calendar: &dyn MarketCalendar,
        out: &mut LaneOutput,
    ) {
        let policy = spec.policy;
        for lane in &mut self.wider {
            for minute in minutes {
                let result = lane.push(*minute, policy, calendar);
                out.take(lane.target, result);
            }
            let result = lane.advance(witness, policy, calendar);
            out.take(lane.target, result);
        }
        if let Some(daily) = self.daily.as_mut() {
            let mut days = Vec::new();
            for minute in minutes {
                let result = daily.push(*minute, policy, calendar);
                days.extend(out.take(Timeframe::D1, result));
            }
            let result = daily.advance(witness, policy, calendar);
            days.extend(out.take(Timeframe::D1, result));
            if let Some(weekly) = self.weekly.as_mut() {
                for day in &days {
                    let result = weekly.push(*day, policy, calendar);
                    out.take(Timeframe::W1, result);
                }
                let result = weekly.advance(witness, policy, calendar);
                out.take(Timeframe::W1, result);
            }
        }
    }
}

/// The weekly roll-up of one instrument's provider daily bars (module doc,
/// "Weekly lane"): `D1 → W1` under `RegularOnly`, the one policy a
/// calendar-bounded bar takes.
#[derive(Debug)]
pub(super) struct WeeklyLane {
    lane: DerivedLane,
    /// `(start, revision, identity)` of every daily bar the lane took within
    /// [`WEEKLY_SEEN_DAYS`] of the newest, the latest revision per start, by
    /// start ([`bar_identity`]).
    seen: VecDeque<(i64, u32, u64)>,
}

/// The identity of a daily bar's datum: its values and quality — what
/// [`Interval::upsert`] compares two bars of one revision on. A 64-bit digest
/// (the lane keeps ~48 per instrument, the whole board's weekly lanes a few
/// MB); in memory only, never written.
fn bar_identity(day: &HeldBar) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    day.bar.hash(&mut hasher);
    day.provenance.quality.hash(&mut hasher);
    hasher.finish()
}

impl WeeklyLane {
    pub(super) fn new() -> WeeklyLane {
        WeeklyLane {
            lane: DerivedLane::new(Timeframe::D1, Timeframe::W1),
            seen: VecDeque::new(),
        }
    }

    /// A weekly lane over `lane` (a restored checkpoint's), remembering the
    /// members it holds as taken.
    fn of_lane(lane: DerivedLane) -> WeeklyLane {
        let mut weekly = WeeklyLane {
            lane,
            seen: VecDeque::new(),
        };
        let held: Vec<HeldBar> = weekly
            .lane
            .finalized
            .iter()
            .chain(weekly.lane.forming.iter())
            .flat_map(|interval| interval.members.values().copied())
            .collect();
        for day in &held {
            weekly.remember(day);
        }
        weekly
    }

    /// Whether `day` is a bar the lane took already, or an older revision of
    /// one (module doc, "Weekly lane").
    fn took(&self, day: &HeldBar) -> bool {
        let start = day.bar.ts_ns();
        let Ok(at) = self.seen.binary_search_by_key(&start, |(seen, _, _)| *seen) else {
            return false;
        };
        let (_, revision, identity) = self.seen[at];
        day.provenance.revision < revision
            || (day.provenance.revision == revision && bar_identity(day) == identity)
    }

    /// Remembers `day` as taken, and forgets what lies more than
    /// [`WEEKLY_SEEN_DAYS`] behind the newest.
    fn remember(&mut self, day: &HeldBar) {
        let entry = (day.bar.ts_ns(), day.provenance.revision, bar_identity(day));
        match self
            .seen
            .binary_search_by_key(&entry.0, |(seen, _, _)| *seen)
        {
            Ok(at) => {
                if self.seen[at].1 <= entry.1 {
                    self.seen[at] = entry;
                }
            }
            Err(at) => self.seen.insert(at, entry),
        }
        let Some(&(newest, _, _)) = self.seen.back() else {
            return;
        };
        let floor = newest.saturating_sub(WEEKLY_SEEN_DAYS.saturating_mul(SEEN_DAY_NS));
        while self
            .seen
            .front()
            .is_some_and(|(start, _, _)| *start < floor)
        {
            self.seen.pop_front();
        }
    }

    /// Takes one daily bar ([`HeldBar::from_d1`]) against the market's
    /// `calendar`: first as a member — which closes the forming week when the
    /// day belongs to a later one, or revises a finalized week it corrects —
    /// then as the witness of its own completion, which closes the week it
    /// ends. Emits `W1` bars only (first versions and revisions); a refusal is
    /// the `W1` lane's.
    ///
    /// A bar the lane took already (or an older revision of one) is a
    /// duplicate: nothing is emitted and nothing refused, wherever its week
    /// lies (module doc). Its witness proves nothing the first delivery did
    /// not — every week after it began later.
    pub(super) fn push(&mut self, day: HeldBar, calendar: &dyn MarketCalendar) -> LaneOutput {
        let policy = SessionPolicy::RegularOnly;
        let mut out = LaneOutput::default();
        if self.took(&day) {
            return out;
        }
        let joined = self.lane.push(day, policy, calendar);
        if joined.is_ok() {
            self.remember(&day);
        }
        out.take(Timeframe::W1, joined);
        let witness = Witness {
            at_ns: day.provenance.occurred_at_ns,
            provenance: day.provenance,
            session_close: false,
        };
        let closed = self.lane.advance(witness, policy, calendar);
        out.take(Timeframe::W1, closed);
        out
    }
}

/// What proves time past for the lanes: the start of a source-tape bar, or a
/// session close.
#[derive(Clone, Copy, Debug)]
struct Witness {
    /// Every instant before this one is over.
    at_ns: i64,
    /// The clocks that prove it, which a closed interval inherits.
    provenance: BarProvenance,
    /// A recorded session close ([`BarLanes::close`]), which may also cut an
    /// interval running past it.
    session_close: bool,
}

/// One derived timeframe of one instrument (module doc, "Derived lanes").
#[derive(Clone, Debug)]
struct DerivedLane {
    source: Timeframe,
    target: Timeframe,
    /// The interval the newest members belong to, not yet over.
    forming: Option<Interval>,
    /// Finalized intervals that still take corrections, oldest first, at most
    /// [`REVISABLE_INTERVALS`].
    finalized: VecDeque<Interval>,
    /// Start and provenance of the latest source bar that proved time past:
    /// every interval ending at or before that start is over.
    horizon: Option<(i64, BarProvenance)>,
}

/// One interval of a derived lane.
#[derive(Clone, Debug)]
struct Interval {
    /// Grid start, the derived bar's label.
    start_ns: i64,
    /// Grid end.
    end_ns: i64,
    /// The session close the interval was cut at, before its grid end
    /// (module doc, "Session close"): the derived bar ends there instead.
    cut_ns: Option<i64>,
    /// The latest revision of each member bar, by its start.
    members: BTreeMap<i64, HeldBar>,
    /// Provenance of the source bar that proved the interval over.
    witness: Option<BarProvenance>,
    /// What the lane last emitted for the interval.
    emitted: Option<HeldBar>,
}

impl Interval {
    fn open(start_ns: i64, end_ns: i64, member: HeldBar) -> Interval {
        Interval {
            start_ns,
            end_ns,
            cut_ns: None,
            members: BTreeMap::from([(member.bar.ts_ns(), member)]),
            witness: None,
            emitted: None,
        }
    }

    /// Takes a member bar; `true` when the members changed. A lower revision
    /// than the one held is ignored, the same one again is a duplicate unless
    /// its values differ — then it is a conflict, never an overwrite.
    fn upsert(&mut self, member: HeldBar) -> Result<bool, BarRejected> {
        if let Some(any) = self.members.values().next()
            && any.bar.price_scale() != member.bar.price_scale()
        {
            return Err(BarRejected::Malformed(format!(
                "price scale {} does not match the interval's {}",
                member.bar.price_scale(),
                any.bar.price_scale()
            )));
        }
        let revision = member.provenance.revision;
        match self.members.get(&member.bar.ts_ns()) {
            Some(held) if revision < held.provenance.revision => Ok(false),
            Some(held) if revision == held.provenance.revision => {
                if held.bar == member.bar && held.provenance.quality == member.provenance.quality {
                    Ok(false)
                } else {
                    Err(BarRejected::RevisionConflict {
                        occurred_at_ns: member.provenance.occurred_at_ns,
                        revision,
                    })
                }
            }
            _ => {
                self.members.insert(member.bar.ts_ns(), member);
                Ok(true)
            }
        }
    }
}

impl DerivedLane {
    fn new(source: Timeframe, target: Timeframe) -> DerivedLane {
        DerivedLane {
            source,
            target,
            forming: None,
            finalized: VecDeque::new(),
            horizon: None,
        }
    }

    /// A witness — the start of a source-tape bar, or a session close —
    /// proves every instant before it over: the forming interval closes when
    /// it ends by then, with the witness's clocks as the proof. A session
    /// close also cuts the forming interval when it runs past the close
    /// ([`DerivedLane::cuts`]). An older witness moves the horizon nowhere;
    /// since the forming interval always ends after the horizon, only a cut
    /// can still close it.
    fn advance(
        &mut self,
        witness: Witness,
        policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
    ) -> Result<Option<HeldBar>, BarRejected> {
        if self.horizon.is_none_or(|(seen, _)| seen < witness.at_ns) {
            self.horizon = Some((witness.at_ns, witness.provenance));
        }
        let Some(forming) = self.forming.as_ref() else {
            return Ok(None);
        };
        let cut_ns = if forming.end_ns <= witness.at_ns {
            None
        } else if witness.session_close && self.cuts(forming, witness.at_ns, policy, calendar)? {
            Some(witness.at_ns)
        } else {
            return Ok(None);
        };
        let Some(mut closing) = self.forming.take() else {
            return Ok(None);
        };
        closing.witness = Some(witness.provenance);
        closing.cut_ns = cut_ns;
        self.finalize(closing, policy, calendar)
    }

    /// Does a session close at `close_ns` cut `interval` (module doc, "Session
    /// close")? Only an interval of a fixed-width lane that began before the
    /// close and ends after it, when the policy admits nothing between the
    /// close and its end — no member that could still arrive would enter the
    /// aggregate, so the bar is whole at the close. A `D1` interval ends at
    /// its session's own close, and a `W1` interval spans closes by design:
    /// neither is ever cut.
    fn cuts(
        &self,
        interval: &Interval,
        close_ns: i64,
        policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
    ) -> Result<bool, BarRejected> {
        if interval_ns(self.target).is_none()
            || interval.start_ns >= close_ns
            || interval.end_ns <= close_ns
        {
            return Ok(false);
        }
        Ok(!admits_between(
            policy,
            calendar,
            close_ns,
            interval.end_ns,
        )?)
    }

    /// Takes one member bar; `Some` is a derived bar emitted — a revision of a
    /// finalized interval, or the first version of one that is over already.
    fn push(
        &mut self,
        member: HeldBar,
        policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
    ) -> Result<Option<HeldBar>, BarRejected> {
        let (start_ns, end_ns) = self.bounds(member.bar.ts_ns(), policy, calendar)?;
        // A correction of a finalized interval.
        if let Some(at) = self
            .finalized
            .iter()
            .position(|interval| interval.start_ns == start_ns)
        {
            if !self.finalized[at].upsert(member)? {
                return Ok(None);
            }
            return self.derive(at, policy, calendar);
        }
        // A member of the interval still forming.
        if let Some(forming) = self.forming.as_mut()
            && forming.start_ns == start_ns
        {
            forming.upsert(member)?;
            return Ok(None);
        }
        // An interval that is over and never formed — its first member arrived
        // after the tape had passed its end. It is finalized on arrival while
        // the lane still corrects that far back; anything older is refused.
        if let Some((seen, witness)) = self.horizon
            && end_ns <= seen
        {
            let within = self.finalized.len() < REVISABLE_INTERVALS
                || self
                    .finalized
                    .front()
                    .is_some_and(|oldest| start_ns > oldest.start_ns);
            if !within {
                return Err(BarRejected::RevisionWindowClosed {
                    timeframe: self.target,
                    occurred_at_ns: member.provenance.occurred_at_ns,
                });
            }
            let mut late = Interval::open(start_ns, end_ns, member);
            late.witness = Some(witness);
            return self.finalize(late, policy, calendar);
        }
        match self.forming.as_ref().map(|forming| forming.start_ns) {
            // Earlier than the forming interval, yet not over: nothing the
            // lane holds can take it.
            Some(forming_start) if start_ns < forming_start => {
                Err(BarRejected::RevisionWindowClosed {
                    timeframe: self.target,
                    occurred_at_ns: member.provenance.occurred_at_ns,
                })
            }
            // The next interval. A forming one before it is over — the member
            // itself starts after its end and is the proof.
            Some(_) => {
                let next = Interval::open(start_ns, end_ns, member);
                let Some(mut closing) = self.forming.replace(next) else {
                    return Ok(None);
                };
                closing.witness = Some(member.provenance);
                self.finalize(closing, policy, calendar)
            }
            None => {
                self.forming = Some(Interval::open(start_ns, end_ns, member));
                Ok(None)
            }
        }
    }

    /// `[start, end)` of the interval a member bar starting at `ts_ns` belongs
    /// to — the resample kernel's own grouping, never a second one.
    fn bounds(
        &self,
        ts_ns: i64,
        policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
    ) -> Result<(i64, i64), BarRejected> {
        match self.target {
            Timeframe::D1 | Timeframe::W1 => {
                let date = local_datetime(ts_ns, market_tz(calendar.market())).date_naive();
                match session_interval(self.target, calendar, date).map_err(kernel_refusal)? {
                    Some(interval) if interval.start_ns <= ts_ns && ts_ns < interval.end_ns => {
                        Ok((interval.start_ns, interval.end_ns))
                    }
                    _ => Err(BarRejected::Malformed(format!(
                        "a {} bar at {ts_ns} lies in no {} interval",
                        self.source, self.target
                    ))),
                }
            }
            _ => ResampleSpec::for_trading_day(self.source, self.target, policy, calendar, ts_ns)
                .and_then(|spec| spec.bucket_bounds(ts_ns))
                .map_err(kernel_refusal),
        }
    }

    /// Files a finalized interval, emits its first derivation, and keeps
    /// [`REVISABLE_INTERVALS`] of them.
    fn finalize(
        &mut self,
        interval: Interval,
        policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
    ) -> Result<Option<HeldBar>, BarRejected> {
        let at = self
            .finalized
            .partition_point(|held| held.start_ns < interval.start_ns);
        self.finalized.insert(at, interval);
        let emitted = self.derive(at, policy, calendar);
        while self.finalized.len() > REVISABLE_INTERVALS {
            self.finalized.pop_front();
        }
        emitted
    }

    /// Aggregates finalized interval `at`; `Some` when the result is new or
    /// differs from what was last emitted for it.
    fn derive(
        &mut self,
        at: usize,
        policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
    ) -> Result<Option<HeldBar>, BarRejected> {
        let (source_tf, target_tf) = (self.source, self.target);
        let interval = &mut self.finalized[at];
        let witness = interval
            .witness
            .ok_or_else(|| BarRejected::Malformed("a finalized interval has no witness".into()))?;
        let members: Vec<Bar> = interval.members.values().map(|member| member.bar).collect();
        let first_ns = members.first().map_or(interval.start_ns, Bar::ts_ns);
        let resampled = match target_tf {
            Timeframe::D1 | Timeframe::W1 => resample_sessions(
                &members,
                &SessionResampleSpec {
                    source_tf,
                    target_tf,
                    session_policy: policy,
                },
                calendar,
                interval.end_ns,
            ),
            _ => ResampleSpec::for_trading_day(source_tf, target_tf, policy, calendar, first_ns)
                .and_then(|spec| resample_until(&members, &spec, interval.end_ns)),
        }
        .map_err(kernel_refusal)?;
        let bar = match resampled.bars() {
            // The policy admitted none of the members: nothing to emit.
            [] => return Ok(None),
            [bar] if bar.ts_ns() == interval.start_ns => bar.bar(),
            _ => {
                return Err(BarRejected::Malformed(format!(
                    "the members of the {target_tf} interval at {} aggregate to another interval",
                    interval.start_ns
                )));
            }
        };
        let mut available_at_ns = witness.available_at_ns;
        let mut ingested_at_ns = witness.ingested_at_ns;
        // The aggregate holds the members the session policy admitted, so it
        // takes their worst quality; a member the policy excluded — a
        // close-auction minute under `RegularOnly` (KR 15:30, US 16:00) — is
        // in no part of the bar and lends it none. A DEGRADED `S1` bar is the
        // stream aggregator's mark of a feed outage overlapping that second;
        // the mark carries no reason, so a lane has nothing to weigh it by and
        // does not guess.
        let mut quality = Quality::Healthy;
        for member in interval.members.values() {
            available_at_ns = available_at_ns.max(member.provenance.available_at_ns);
            ingested_at_ns = ingested_at_ns.max(member.provenance.ingested_at_ns);
            if policy_admits(policy, calendar, member.bar.ts_ns()).map_err(kernel_refusal)? {
                quality = worse_of(quality, member.provenance.quality);
            }
        }
        let revision = match interval.emitted {
            None => 0,
            Some(previous) if previous.bar == bar && previous.provenance.quality == quality => {
                return Ok(None);
            }
            Some(previous) => previous
                .provenance
                .revision
                .checked_add(1)
                .ok_or_else(|| BarRejected::Malformed("revision overflows".into()))?,
        };
        let derived = HeldBar {
            bar,
            provenance: BarProvenance {
                occurred_at_ns: interval.cut_ns.unwrap_or(interval.end_ns),
                available_at_ns,
                ingested_at_ns,
                revision,
                quality,
                session_truncated: interval.cut_ns.is_some(),
            },
        };
        interval.emitted = Some(derived);
        Ok(Some(derived))
    }
}
