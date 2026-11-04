//! The Shadow venue's market tape, read from the lake (`plan/impl/IMP-80-SHADOW.md`
//! §3, §5, §6; `WAVE3_CONTRACT` "Execd process").
//!
//! [`ShadowExecutionAdapter`] prices an order against the [`MarketSnapshot`]s it
//! was handed through `observe_market`, and until now only a test ever handed it
//! any. [`ShadowMarketFeed`] is the producer: it reads the committed `bars`
//! partitions the streaming process writes (`stock_stream::pipeline::LakeWriter`),
//! read-only and through the same decoder the runtime's `LakeReplaySource` uses
//! ([`read_committed_bars`]), and turns every S1 bar into the points a bar-only
//! tape can honestly state.
//!
//! # No look-ahead
//!
//! A bar enters the tape at the first [`ShadowMarketFeed::advance`] whose `now`
//! has reached the instant the bar became knowable — its `pit_available_at_ns`
//! ("when we learned the bar was complete"), and never before the second it
//! summarizes has ended — and never ahead of an earlier second the committed
//! generation already names (in-order release). Its points are stamped inside
//! that second, so every point on the tape is in the past of the `now` it was
//! admitted at: an order submitted at `now` can only trade against seconds that
//! close after it.
//!
//! Each second enters the tape once, as the revision that became knowable first
//! (lowest `pit_available_at_ns`, then lowest revision). A correction committed
//! after the second is on the tape is counted
//! ([`FeedAdvance::revisions_ignored`]) and not applied: the venue already showed
//! the original, and a tape that rewrote its past would make a fill depend on
//! when it was priced. The rule is restart-invariant — a feed rebuilt from the
//! same generations with a later `now` admits the same revisions.
//!
//! # One bar, four points
//!
//! A bar records which prices printed in its second and how much traded, never
//! when. The feed lays its four prices out by the common bar-path convention
//! ([`bar_path`]) at the quarter marks of the second ([`POINT_OFFSETS_NS`]), each
//! point printing `floor(volume / 4)` shares ([`POINTS_PER_BAR`]) under
//! [`TradeOrigin::BarClose`], so every fill priced on a print is `BAR_ONLY`
//! (`IMP-80` §5). All three are `[U]` conventions. A second that did not
//! trade has no row in the lake (the pipeline writes `TRADED` bars only), so it
//! becomes no point — never a zero.
//!
//! # The book
//!
//! A feed built [`ShadowMarketFeed::with_book`] hands every point the book the
//! collector committed (the `quotes` dataset, `stock_stream::quotes`) as it was
//! knowable at the point's instant — the runner's own reader (`LakeQuotes`,
//! `composition/quotes.rs`), so the planner and the venue's fills see one book:
//! the newest row with `pit_available_at_ns` at or before the
//! point, `NORMAL` → `HEALTHY`, `STALE` → `STALE`, `LOCKED` → `DEGRADED`, and a
//! `CROSSED`, `ONE_SIDED` or `EMPTY` book no book at all (never the one before
//! it). The collector writes a book only when it changed, so points after the
//! last one keep it — and it ages. Every point carries the book's freshness
//! instant ([`MarketSnapshot::with_book_at`]) — a streamed book's own event
//! time, a REST snapshot's query receipt (owner decision 2026-10-08,
//! `composition/quotes.rs`) — which preflight dates the quote at, so check 13
//! holds the book to the deployment's quote tolerance
//! (`StaleThresholds::quote_ns`) at the age the planner judged. The fill models have no age:
//! a book older than that tolerance at a point is stated `STALE` there, so no
//! fill prices on it (the order trades against the print instead). A MARKET
//! order on a book prices off the touch and the displayed size, and a LIMIT
//! order meets the book at its price — crossing the displayed opposite size,
//! or joining the queue shown at its own (`realistic_fill.v3`). The tape's
//! prints stay bar prints. A feed without a book states none: a resting limit
//! fills only on a print through it, a market order trades against the print,
//! and check 13 refuses a non-protective `MARKET` order (`QUOTE_REQUIRED`). A
//! book that cannot be read is reported ([`FeedAdvance::degraded`], once per
//! instrument and advance) and the instrument's points of that advance carry
//! none.
//!
//! # The book at the order's instant (FIX-1029 Q)
//!
//! A point is a traded second, and a second's bar is on the lake only once the
//! instrument's next print closes it: a name that prints every half minute has
//! a last point half a minute old while its book moves every second (KR-PAPER-1
//! 006280, 2026-10-28: the 09:00:51 bar committed at 09:01:23.8; preflight at
//! 09:01:26.4 read the book of that point, row 09:00:50, `QUOTE_STALE` 36.4 s,
//! while the lake held the book received at 09:01:25.8 — 153 refused exits on
//! 10-26–28). So each advance also reads, with a second reader of the same
//! `quotes` dataset that only moves forward (`LakeQuotes` re-decodes a
//! partition for an instant earlier than the last it answered, and the points
//! trail `now`), every regular tape's newest book knowable at `now` and hands it
//! to the venue ([`ShadowExecutionAdapter::admit_live_book`]); preflight dates
//! its quote by that book when it is newer than the point's
//! ([`FeedAdvance::live_books`]). The fills, the points and check 8's market
//! lane are unchanged. A book that answers none, or does not read
//! ([`FeedAdvance::degraded`]), leaves the point's book.
//!
//! The session phase of a point is the market calendar's state at the bar's
//! second ([`phase_of`]), restated by the VI lane in the regular session
//! ("The VI lane" below). The pipeline aggregates regular-session prints only
//! (`PipelineConfig::for_session`), so the phase is `REGULAR` in practice; a bar
//! from any other state keeps that state, and an auction point carries no
//! auction price because a bar cannot say which print was the match (`IMP-80`
//! §6: it then fills nothing).
//!
//! # The VI lane
//!
//! The book source also states the instrument's KRX VI (변동성완화장치) state
//! (`QuoteSource::vi`: `LakeQuotes` reads the collector's polled `vi_state`
//! below the same lake root — the runner's own reader and rule,
//! `composition/vi.rs`). A point the calendar places in the regular session
//! is restated by what that source answers at the point's own instant
//! ([`PointVi`]):
//!
//! | answer | the point |
//! |---|---|
//! | `ACTIVE` | `VI` — a single-price call; its book and print are kept |
//! | `CLEAR`, `NotApplicable` (US) | unchanged |
//! | unknown: no VI source (`NO_VI_SOURCE`) | unchanged — the source keeps no VI lane, as a feed without a book states no book |
//! | unknown: the newest answer older than `VI_MAX_AGE_NS` | unchanged phase, quality `STALE` |
//! | unknown: no answer today, an unreadable answer or partition | unchanged phase, quality `MISSING` |
//!
//! An unknown state is never a call and never a clear one: the phase stays
//! the calendar's, so a working order keeps trading on the tape, and the
//! lane's quality says the VI is not known, so preflight check 8 refuses new
//! risk there and passes a protective exit (`MARKET_QUALITY_NOT_HEALTHY`,
//! `PROTECTIVE_OVERRIDE`) — the X-3 reading the runner already holds
//! (`STRATEGY.md` §5-1) — and, on a `STALE` lane, an order that only reduces a
//! holding (`EXEC_MARKET_STALE_RISK_REDUCING_ONLY`; its quote is still check 13's). A call prints nothing until it matches, so on the
//! tape a call is seen mostly on the seconds that printed after its match,
//! before the 10 s poll answered clear; the fill models take the first print
//! at or after a call began as its single price (`stock_execution`
//! `Reason::ViUncrossApproximated`, `[U]`). A call the poll saw clear before
//! any second printed leaves no `VI` point at all, and the order trades as if
//! there had been none (`[U]`: the poll's 10 s grain, not the venue's
//! instant). Calendar phases other than the regular session are not restated:
//! a VI in the closing call lengthens an auction this tape gives no price for.
//!
//! When the calendar says the session is complete, the feed adds one price-less
//! `CLOSED` point at that instant ([`FeedAdvance::markers`]): the tape then
//! states that the session ended, so a resting `DAY` order reaches its deadline
//! on the venue and preflight sees a closed market instead of the last
//! continuous second.
//!
//! # The after-market lane
//!
//! A held instrument (or one with an order) the driver names
//! ([`ShadowMarketFeed::set_extended_instruments`]) also takes the collector's
//! extended-session minutes (`stock_stream::tape::TAPE_EXT_DATASET`,
//! `bars_rest_ext`, `tf=M1`) inside the broker's windows
//! (`super::extended_hours`: the KRX after-market 16:00–20:00, the US pre-market
//! and the after-market as far as KIS takes orders) — 정민님 결정 ⑦: a
//! protective sell there is priced on them. Each minute becomes four
//! [`SessionPhase::AfterMarket`] points at 1, 15, 30 and 45 s
//! ([`EXT_POINT_OFFSETS_NS`], `[U]` like the S1 quarter marks; 1 s, not 0, so a
//! minute at the regular close never lands on its marker), released once the
//! minute ended and its row was received (`ingested_at_ns`, else the
//! generation's commit), the highest revision received by then, in minute
//! order; a minute behind the tape is counted, never forced in. There is no
//! book (the collector keeps none there), so a market sell trades against the
//! print with the day's impact hints. When a window closes, every lane
//! instrument that printed in it gets a price-less `CLOSED` marker at the
//! close, so an order for that session expires on the tape. The venue is told
//! the day's windows at every advance
//! ([`ShadowExecutionAdapter::note_extended_windows`]): an extended order's
//! deadline is its window's close.
//!
//! NXT's pre- and after-market (정민님 결정 ⑦ D7, `super::extended_hours`) are
//! a lane of their own, read and released by the same rules: the collector's
//! NXT minutes (`composition::extended_tape::NXT_DATASET`, `bars_nxt`, KR only,
//! `bars_rest_ext`'s layout) inside NXT's windows go onto the instrument's NXT
//! tape — the venue's tape of NXT prints
//! ([`ShadowExecutionAdapter::observe_nxt_market`]), with its own last instant,
//! digest ([`ShadowMarketFeed::nxt_tape_digest`]) and close markers — never
//! onto its own: KRX's after-market overlaps NXT's, and a tape only moves
//! forward. An NXT-session order is priced on the NXT tape alone, every other
//! order never on it. The instrument's own tape takes `bars_rest_ext` minutes
//! inside the other sessions' windows only, so KRX's closing-price minutes
//! (15:40–16:00), which NXT's after-market window holds, never reach it.
//!
//! # Impact hints
//!
//! A market order's price carries the square-root impact term, which needs the
//! name's daily volume and volatility; a point without them fills a market order
//! nothing (`LIQUIDITY_HINT_MISSING`) and the order waits for a point that has
//! them. The source is injected ([`ImpactHints`]); [`LakeDailyHints`] computes
//! them from committed `D1` partitions, and [`NoImpactHints`] states that there
//! is none. Hints are never invented: a point whose source has nothing carries
//! none, and [`FeedAdvance::hints_missing`] counts it.
//!
//! # Determinism
//!
//! No clock is read. The same generations and the same sequence of `now` produce
//! the same points, and every generation read is recorded
//! ([`FeedAdvance::partitions`], [`ShadowMarketFeed::provenance`]) so a replay can
//! be pinned to it. [`ShadowMarketFeed::tape_digest`] chains every point handed
//! to the venue, its book included, so two runs — or a run and its restart —
//! can be shown to have priced on the same tape without keeping the tape twice.
//! A book committed after the point it would have joined went on the tape is
//! not added to it: like a late bar, the venue already showed that instant.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Datelike, Months, NaiveDate, TimeZone};
use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_data::calendar::{MarketCalendar, SessionState, local_datetime, market_tz};
use stock_data::regime::{ANNUALIZATION_TRADING_DAYS, realized_vol};
use stock_data::volume_basis::effective_bar_quality;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::lake::{
    INTRADAY_DEFAULT_BUCKETS, MAX_BUCKETS, bars_partition, bars_partition_bucketed,
};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Price, Qty};
use stock_domain::quality::Quality;
use stock_execution::{MarketPoint, Ppm, QuoteSnapshot, SessionPhase, Trade, TradeOrigin};
use stock_stream::pipeline::{
    BARS_DATASET, BarRow, CommittedBars, read_committed_bars, read_committed_bars_in,
};
use stock_stream::tape::TAPE_EXT_DATASET;

use super::extended_hours::ExtendedWindow;
use super::{MarketSnapshot, ShadowExecutionAdapter};
use crate::composition::at_market_scale;
use crate::composition::extended_tape::NXT_DATASET;
use crate::composition::runner::QuoteSource;
use crate::composition::vi::{ViState, ViUnknown};
use crate::service::Time;

/// One S1 interval.
const SECOND_NS: i64 = 1_000_000_000;

/// Points one S1 bar becomes on the tape.
pub const POINTS_PER_BAR: usize = 4;

/// Where inside its second each of a bar's points is stamped: the quarter marks.
///
/// `[U]` — a convention, not an observation: a bar does not record when inside
/// its second each price printed, and spacing the points evenly claims nothing
/// more than their order. All four fall before the second ends, which is what
/// keeps them in the past of the instant the bar became knowable.
pub const POINT_OFFSETS_NS: [i64; POINTS_PER_BAR] = [0, 250_000_000, 500_000_000, 750_000_000];

/// Where inside its minute each of an extended-session bar's points is
/// stamped (module doc, "The after-market lane"). `[U]`, a convention.
pub const EXT_POINT_OFFSETS_NS: [i64; POINTS_PER_BAR] = [
    1_000_000_000,
    15_000_000_000,
    30_000_000_000,
    45_000_000_000,
];

/// How often the after-market lane looks for new generations of its buckets.
pub const EXT_REFRESH_NS: i64 = 5_000_000_000;

/// Rows one after-market bucket generation may hold before it is refused
/// unread (`[U]`, as `composition::extended_tape`).
const EXT_MAX_BUCKET_ROWS: u64 = 2_000_000;

/// One M1 interval.
const MINUTE_NS: i64 = 60_000_000_000;

/// Completed sessions the impact hints average over — the mean daily volume and
/// the close-to-close volatility (`HINT_SESSIONS` returns need
/// `HINT_SESSIONS + 1` closes). The window of the platform's `avg_volume_20`
/// and `rv20` (`stock_data::indicators::avg_volume`,
/// `stock_data::regime::RV_SHORT_WINDOW`).
pub const HINT_SESSIONS: usize = 20;

/// Calendar months of `D1` partitions a hint reads, today's month included.
/// A `D1` partition is one month (`stock_domain::lake::bars_period`), and three
/// months always hold the `HINT_SESSIONS + 1` sessions before any date.
pub const HINT_MONTHS: u32 = 3;

/// Most bars one [`ShadowMarketFeed::advance`] releases across every instrument.
///
/// `[U]` — a host liveness bound, not a trading parameter: steady state releases
/// one bar per traded second per instrument, so the bound only bites on a
/// catch-up (a registration or a restart mid-session), which it spreads over
/// ticks instead of stalling the execd loop that renews the lease. What it held
/// back is [`FeedAdvance::backlog`]. 512, not the first 4,096: an evening restart
/// (2026-09-28 19:06) replayed the whole KR day at 4,096 bars an advance, ~5 s a
/// step, the runtime timed execd out (EXECUTION_PEER_TIMEOUT) and fenced it
/// (HOST_WRITER_FENCED); ~1.2 ms a bar measured, so 512 keeps a step well under 1 s.
pub const MAX_BARS_PER_ADVANCE: usize = 512;

/// Why the feed could not state something.
#[derive(Debug, thiserror::Error)]
pub enum FeedError {
    /// A committed row cannot be stated as market points.
    #[error("bar {instrument} at {ts_ns} revision {revision}: {reason}")]
    Bar {
        /// Instrument of the row.
        instrument: String,
        /// Its second.
        ts_ns: i64,
        /// Its revision.
        revision: u32,
        /// What is wrong with it.
        reason: String,
    },
    /// The lake refused a read.
    #[error("lake partition {partition}: {reason}")]
    Lake {
        /// Partition below the `bars` dataset.
        partition: String,
        /// What the lake said.
        reason: String,
    },
    /// The book of a point could not be read or stated; the point carries
    /// none.
    #[error("book of {instrument} at {at_ns}: {reason}")]
    Book {
        /// Instrument of the point.
        instrument: String,
        /// The point's instant.
        at_ns: i64,
        /// What went wrong.
        reason: String,
    },
    /// An instant or a date the feed has to compute does not exist.
    #[error("shadow market feed: {0}")]
    Contract(String),
    /// The venue refused a point the feed built. The feed keeps its own tape
    /// strictly ascending, so this is a defect, not a data condition.
    #[error(transparent)]
    Venue(#[from] DomainError),
}

impl FeedError {
    fn bar(row: &BarRow, reason: impl Into<String>) -> FeedError {
        FeedError::Bar {
            instrument: row.instrument_id.clone(),
            ts_ns: row.ts_ns,
            revision: row.revision,
            reason: reason.into(),
        }
    }
}

// ─────────────────────────────────────────────────────────── bar → points

/// The fill models' phase for a calendar state.
///
/// `AFTER_HOURS` is a different venue with its own book, which the fill models
/// deliberately have no phase for (`SessionPhase`), so it is `CLOSED` here: a
/// print there is never a fill on the regular book. `HALTED` never comes from a
/// calendar; it is mapped for completeness.
pub const fn phase_of(state: SessionState) -> SessionPhase {
    match state {
        SessionState::Regular => SessionPhase::Regular,
        SessionState::OpenAuction => SessionPhase::OpeningAuction,
        SessionState::CloseAuction => SessionPhase::ClosingAuction,
        SessionState::PreOpen => SessionPhase::PreOpen,
        SessionState::AfterHours | SessionState::Closed => SessionPhase::Closed,
        SessionState::Halted => SessionPhase::Halt,
    }
}

/// The order a bar's four prices are laid on the tape: `O, L, H, C` when the
/// bar closed at or above its open, `O, H, L, C` when it closed below.
///
/// `[U]` — the common bar-path convention of bar-driven backtesters (an up bar
/// dips before it rallies, a down bar rallies before it falls), not an
/// observation. It does not depend on any order's side: one tape per instrument
/// is shared by every order on it, a buy and a sell alike, so a side-dependent
/// path could not be stated at all.
pub fn bar_path(bar: &BarRow) -> [i64; POINTS_PER_BAR] {
    if bar.close >= bar.open {
        [bar.open, bar.low, bar.high, bar.close]
    } else {
        [bar.open, bar.high, bar.low, bar.close]
    }
}

/// The points one committed S1 bar becomes, at `session`, with the impact hint
/// and the book each point's instant supports — the book with the instant it
/// was observed (module doc, "The book": `None` on a tape without one).
///
/// Every point prints `floor(volume / 4)` shares at its price
/// ([`TradeOrigin::BarClose`]); when that is zero the point carries no print at
/// all rather than an invented size, so a bar that traded fewer than four
/// shares states its second and nothing fillable. The snapshot quality is the
/// bar's own (`HEALTHY`, or `DEGRADED` when an outage overlapped the second),
/// except a KIS US REST-tape / minute-history row's, which is the quality its
/// values earn whatever its label says — the readers' one rule
/// (`stock_data::volume_basis::effective_bar_quality`, as
/// `NormalizedFact::from_bar_of`): rows written before 2026-10-05 carry a
/// blanket `DEGRADED`.
///
/// # Errors
///
/// Prices are the bar's at its market's one price scale, the runtime's rule
/// (`composition/source.rs`, "One price scale per market"), so a book the
/// quote reader answers at that scale meets a bar whose frame carried fewer
/// decimals.
///
/// [`FeedError::Bar`] for a row that cannot be true — a price scale finer
/// than the market's and the lake's finest, an unknown quality code,
/// a non-positive price, a high below the open or close, a low above them, a
/// negative volume, or an instant that leaves `i64` — and for a book at
/// another price scale than the bar's or observed after its point.
pub fn bar_points(
    bar: &BarRow,
    session: SessionPhase,
    hints: &[Option<ImpactHint>; POINTS_PER_BAR],
    books: &[Option<(QuoteSnapshot, i64)>; POINTS_PER_BAR],
) -> Result<[MarketSnapshot; POINTS_PER_BAR], FeedError> {
    bar_points_at(bar, session, hints, books, &POINT_OFFSETS_NS)
}

/// [`bar_points`] with the points stamped at `offsets` inside the bar's
/// interval — [`EXT_POINT_OFFSETS_NS`] for an after-market minute.
///
/// # Errors
///
/// As [`bar_points`].
pub fn bar_points_at(
    bar: &BarRow,
    session: SessionPhase,
    hints: &[Option<ImpactHint>; POINTS_PER_BAR],
    books: &[Option<(QuoteSnapshot, i64)>; POINTS_PER_BAR],
    offsets: &[i64; POINTS_PER_BAR],
) -> Result<[MarketSnapshot; POINTS_PER_BAR], FeedError> {
    // The market's one price scale, the runtime's rule
    // (`composition/source.rs`, "One price scale per market").
    let mut scaled = bar.clone();
    at_market_scale(&mut scaled).map_err(|error| FeedError::bar(bar, error.to_string()))?;
    let bar = &scaled;
    let label = Quality::from_code(&bar.quality)
        .map_err(|error| FeedError::bar(bar, format!("quality: {error}")))?;
    let market = MarketId::from_code(&bar.market)
        .map_err(|error| FeedError::bar(bar, format!("market: {error}")))?;
    let quality = effective_bar_quality(
        market,
        &bar.source_id,
        label,
        bar.low,
        bar.high,
        bar.volume,
        bar.turnover,
    );
    for (name, raw) in [
        ("open", bar.open),
        ("high", bar.high),
        ("low", bar.low),
        ("close", bar.close),
    ] {
        if raw <= 0 {
            return Err(FeedError::bar(bar, format!("{name} {raw} is not a price")));
        }
    }
    if bar.high < bar.open.max(bar.close) || bar.low > bar.open.min(bar.close) {
        return Err(FeedError::bar(
            bar,
            format!(
                "high {} and low {} do not bound open {} and close {}",
                bar.high, bar.low, bar.open, bar.close
            ),
        ));
    }
    if bar.volume < 0 {
        return Err(FeedError::bar(bar, format!("volume {} < 0", bar.volume)));
    }
    let share = bar.volume / POINTS_PER_BAR as i64;
    let mut points = Vec::with_capacity(POINTS_PER_BAR);
    for (((raw, offset), hint), book) in bar_path(bar)
        .into_iter()
        .zip(offsets.iter().copied())
        .zip(hints.iter())
        .zip(books.iter())
    {
        let at_ns = bar
            .ts_ns
            .checked_add(offset)
            .ok_or_else(|| FeedError::bar(bar, "point instant leaves i64"))?;
        let trade = if share > 0 {
            let price = Price::new(raw, bar.price_scale)
                .map_err(|error| FeedError::bar(bar, format!("price: {error}")))?;
            let size = Qty::new(share, 0)
                .map_err(|error| FeedError::bar(bar, format!("size: {error}")))?;
            Some(
                Trade::new(price, size, TradeOrigin::BarClose)
                    .map_err(|error| FeedError::bar(bar, error.to_string()))?,
            )
        } else {
            None
        };
        let point = MarketPoint::new(
            at_ns,
            book.map(|(quote, _)| quote),
            trade,
            session,
            None,
            hint.map(|hint| hint.volume),
            hint.map(|hint| hint.volatility),
        )
        .map_err(|error| FeedError::bar(bar, error.to_string()))?;
        points.push(match book {
            Some((_, observed_at_ns)) => {
                MarketSnapshot::with_book_at(point, quality, *observed_at_ns)
                    .map_err(|error| FeedError::bar(bar, error.to_string()))?
            }
            None => MarketSnapshot::new(point, quality),
        });
    }
    points
        .try_into()
        .map_err(|_| FeedError::bar(bar, "a bar is four points"))
}

// ─────────────────────────────────────────────────────────── the VI lane

/// What the VI lane says about one regular-session point (module doc, "The VI
/// lane").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointVi {
    /// Nothing to restate: no VI in force, a market without VI, or a source
    /// that keeps no VI lane.
    Unstated,
    /// A VI single-price call is in force: the point is `VI`.
    Call,
    /// The VI state is not known: the point's quality is at best this.
    Unknown(Quality),
}

impl PointVi {
    /// The restatement a VI answer calls for (module doc, "The VI lane").
    pub const fn of(state: ViState) -> PointVi {
        match state {
            ViState::Active => PointVi::Call,
            ViState::NotApplicable
            | ViState::Clear { .. }
            | ViState::Unknown {
                why: ViUnknown::NoSource,
            } => PointVi::Unstated,
            ViState::Unknown {
                why: ViUnknown::Stale,
            } => PointVi::Unknown(Quality::Stale),
            ViState::Unknown {
                why: ViUnknown::NoObservation | ViUnknown::Unreadable | ViUnknown::LakeUnreadable,
            } => PointVi::Unknown(Quality::Missing),
        }
    }

    /// `snapshot` as the VI lane restates it. [`PointVi::Unstated`] returns it
    /// untouched, so a tape whose VI lane states nothing is the tape the feed
    /// built before it read VI at all.
    ///
    /// # Errors
    ///
    /// [`FeedError::Contract`] when the restated point cannot be built — it
    /// is the same evidence under another phase, so this is a defect.
    pub fn restate(self, snapshot: MarketSnapshot) -> Result<MarketSnapshot, FeedError> {
        let (session, quality) = match self {
            PointVi::Unstated => return Ok(snapshot),
            PointVi::Call => (SessionPhase::Vi, snapshot.quality()),
            // A lane already below `DEGRADED` keeps its own word; a usable one
            // is not usable while the VI is unknown.
            PointVi::Unknown(unknown) => (
                snapshot.point().session(),
                match snapshot.quality() {
                    Quality::Healthy | Quality::Degraded => unknown,
                    other => other,
                },
            ),
        };
        let point = snapshot.point();
        let restated = MarketPoint::new(
            point.at_ns(),
            point.quote(),
            point.trade(),
            session,
            point.auction_price(),
            point.volume_hint(),
            point.volatility_hint(),
        )
        .map_err(|error| FeedError::Contract(format!("VI restatement: {error}")))?;
        match snapshot.book() {
            Some((_, observed_at_ns)) => {
                MarketSnapshot::with_book_at(restated, quality, observed_at_ns)
                    .map_err(|error| FeedError::Contract(format!("VI restatement: {error}")))
            }
            None => Ok(MarketSnapshot::new(restated, quality)),
        }
    }
}

// ─────────────────────────────────────────────────────────── impact hints

/// The two liquidity inputs of the square-root impact law a market order is
/// priced with (`stock_execution::impact_ppm`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ImpactHint {
    /// Mean daily traded volume, whole shares — the law's `V`, in the unit of
    /// order quantity. Always positive: a zero mean is no liquidity figure.
    pub volume: Qty,
    /// Daily close-to-close volatility, ppm of price — the law's `σ`.
    pub volatility: Ppm,
}

/// Where impact hints come from.
pub trait ImpactHints {
    /// The hint for a point of `instrument` at `at_ns`, from data knowable at
    /// `at_ns` only; `Ok(None)` when the source has none — never a default.
    ///
    /// # Errors
    ///
    /// [`FeedError`] when the source could not be read at all. The feed then
    /// admits the point without a hint and records why.
    fn hint(
        &mut self,
        instrument: &InstrumentId,
        at_ns: i64,
    ) -> Result<Option<ImpactHint>, FeedError>;

    /// Every partition generation this source has read, in read order.
    fn provenance(&self) -> Vec<PartitionPin>;
}

/// No hint source: every point is admitted without hints, so a market order on
/// this tape waits (`LIQUIDITY_HINT_MISSING`) — the fill model's honest answer
/// to a venue that states no liquidity.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoImpactHints;

impl ImpactHints for NoImpactHints {
    fn hint(&mut self, _: &InstrumentId, _: i64) -> Result<Option<ImpactHint>, FeedError> {
        Ok(None)
    }

    fn provenance(&self) -> Vec<PartitionPin> {
        Vec::new()
    }
}

/// One committed `D1` session of one instrument.
#[derive(Clone, Copy, Debug)]
struct DailyRow {
    date: NaiveDate,
    revision: u32,
    close: i64,
    scale: u8,
    volume: i64,
    available_at_ns: i64,
}

/// One month partition of `D1` rows, pinned to the generation it was read at.
#[derive(Debug)]
struct DailyMonth {
    /// The trading date this read was made for; a new date re-reads the month.
    read_for: NaiveDate,
    /// Whether every row of the generation was read. An unreadable partition
    /// or a quarantined file may hide the latest sessions, and a window that
    /// silently slid back over them would state an old liquidity as today's.
    complete: bool,
    rows: BTreeMap<String, Vec<DailyRow>>,
    /// Per instrument, its rows the market-scale normalization refused —
    /// that instrument's, not the month's ([`LakeDailyHints`], "A refused
    /// row").
    refused: BTreeMap<String, Vec<RefusedDaily>>,
}

/// A committed `D1` row the market-scale normalization refused.
#[derive(Clone, Debug)]
struct RefusedDaily {
    date: NaiveDate,
    available_at_ns: i64,
    ts_ns: i64,
    revision: u32,
    reason: String,
}

/// Impact hints from committed `D1` partitions (`market=<M>/tf=D1/period=<YYYY-MM>`).
///
/// For a point of an instrument at `at`, with `today` the market-local date of
/// `at`, the window is the last `HINT_SESSIONS + 1` sessions with a `D1` row
/// whose trading date is before `today` **and** whose `pit_available_at_ns` is
/// at or before `at` — the completed sessions this system knew at that instant
/// (a correction takes the highest revision among the knowable ones). Fewer
/// than `HINT_SESSIONS + 1` such sessions: no hint.
///
/// ```text
/// volume     = floor( Σ volume(last 20 sessions) / 20 )                  shares, > 0
/// volatility = ceil( rv20 / (100 · √252) · 10⁶ )                         ppm
/// rv20       = stock_data::regime::realized_vol(last 21 closes, 20)
///            = 100 · √252 · stdev_{ddof=1}( ln(C_i / C_{i−1}), i = 1..20 )
/// ```
///
/// so `volatility` is the sample standard deviation of the last 20 daily log
/// returns, in ppm, rounded up (a larger σ never flatters a market fill), and
/// the window and estimator are the platform's `rv20`. This is the "name's daily
/// volatility" `stock_data::quant::slippage::square_root_impact_bps` expects as
/// `sigma_daily_bps` (1 bp = 100 ppm), and `volume` is its `adv` in shares —
/// the unit `stock_execution::impact_ppm` divides order quantity by. The legacy
/// Python Shadow never had these inputs: it approximated σ by `ATR / arrival`
/// and passed no ADV at all (`stockbot/app/runtime/shadow_lifecycle.py`), so
/// its market fills carried no size term.
///
/// Every month partition is read once per trading date and pinned to that
/// generation ([`ImpactHints::provenance`]); a day whose sessions are all
/// knowable is computed once. What it keeps is bounded by the months and the
/// instruments of the current date.
///
/// # A refused row
///
/// A row the market-scale normalization refuses (`composition/source.rs`,
/// "One price scale per market") is its instrument's, not the month's: every
/// other instrument of the partition reads its hint. That instrument has no
/// hint while its window would reach the refused session — never a window
/// that skips it — and the hint source says why once a date
/// ([`FeedError::Bar`]); a window after the session reads normally. A refused
/// row a knowable row of the same session at its revision or a later one
/// supersedes (a restated session) is none.
pub struct LakeDailyHints {
    root: PathBuf,
    market: MarketId,
    months: BTreeMap<String, DailyMonth>,
    /// The generation each month partition was last read at.
    reads: BTreeMap<String, PartitionPin>,
    /// Instrument → the value once every candidate session before
    /// `settled_for` was knowable, with the instant from which that holds.
    settled: BTreeMap<String, (i64, Option<ImpactHint>)>,
    settled_for: Option<NaiveDate>,
}

impl LakeDailyHints {
    /// Hints for `market` from the lake rooted at `root` (the canonical root the
    /// bars writer commits to).
    pub fn new(root: impl Into<PathBuf>, market: MarketId) -> LakeDailyHints {
        LakeDailyHints {
            root: root.into(),
            market,
            months: BTreeMap::new(),
            reads: BTreeMap::new(),
            settled: BTreeMap::new(),
            settled_for: None,
        }
    }

    /// The `D1` partition that holds `date`.
    fn partition(&self, date: NaiveDate) -> Result<String, FeedError> {
        let domain = bars_partition(self.market, Timeframe::D1, &date.to_string())
            .map_err(|error| FeedError::Contract(format!("D1 partition of {date}: {error}")))?;
        stock_lake::layout::from_domain_partition(BARS_DATASET, &domain).map_err(|error| {
            FeedError::Lake {
                partition: domain,
                reason: error.to_string(),
            }
        })
    }

    /// Reads `partition` for `today` unless it already was.
    ///
    /// A read that fails is pinned as unreadable for `today` — no rows — and
    /// reported once: retrying it for every point would not make it readable
    /// and would bury the report.
    fn load(&mut self, partition: &str, today: NaiveDate) -> Result<(), FeedError> {
        if self
            .months
            .get(partition)
            .is_some_and(|month| month.read_for == today)
        {
            return Ok(());
        }
        let committed = match read_committed_bars(&self.root, partition) {
            Ok(committed) => committed,
            Err(error) => {
                let mut pin = PartitionPin::of(partition, None);
                pin.unreadable = Some(error.to_string());
                self.reads.insert(partition.to_string(), pin);
                self.months.insert(
                    partition.to_string(),
                    DailyMonth {
                        read_for: today,
                        complete: false,
                        rows: BTreeMap::new(),
                        refused: BTreeMap::new(),
                    },
                );
                return Err(FeedError::Lake {
                    partition: partition.to_string(),
                    reason: error.to_string(),
                });
            }
        };
        let pin = PartitionPin::of(partition, committed.as_ref());
        let complete = pin.quarantined.is_empty();
        let tz = market_tz(self.market);
        let mut rows: BTreeMap<String, Vec<DailyRow>> = BTreeMap::new();
        let mut refused: BTreeMap<String, Vec<RefusedDaily>> = BTreeMap::new();
        for row in committed.iter().flat_map(|bars| bars.rows.iter()) {
            // The market's one price scale (`composition/source.rs`, "One
            // price scale per market"); a row it refuses is its instrument's
            // ("A refused row"), never a window of mixed scales.
            let mut scaled = row.clone();
            if let Err(error) = at_market_scale(&mut scaled) {
                refused
                    .entry(row.instrument_id.clone())
                    .or_default()
                    .push(RefusedDaily {
                        date: local_datetime(row.ts_ns, tz).date_naive(),
                        available_at_ns: row.pit_available_at_ns,
                        ts_ns: row.ts_ns,
                        revision: row.revision,
                        reason: error.to_string(),
                    });
                continue;
            }
            let row = &scaled;
            rows.entry(row.instrument_id.clone())
                .or_default()
                .push(DailyRow {
                    date: local_datetime(row.ts_ns, tz).date_naive(),
                    revision: row.revision,
                    close: row.close,
                    scale: row.price_scale,
                    volume: row.volume,
                    available_at_ns: row.pit_available_at_ns,
                });
        }
        self.reads.insert(partition.to_string(), pin);
        self.months.insert(
            partition.to_string(),
            DailyMonth {
                read_for: today,
                complete,
                rows,
                refused,
            },
        );
        Ok(())
    }

    /// The sessions of `instrument` before `today`, one row per date — the
    /// highest revision among those knowable at `at_ns` — the instant from
    /// which every candidate row is knowable, and its newest refused row
    /// before `today` knowable at `at_ns` ("A refused row"); `None` when a
    /// month of the window could not be read whole.
    fn window(
        &mut self,
        instrument: &InstrumentId,
        today: NaiveDate,
        at_ns: i64,
    ) -> Result<HintWindow, FeedError> {
        let first = today
            .with_day(1)
            .ok_or_else(|| FeedError::Contract(format!("{today} has no first day")))?;
        let mut by_date: BTreeMap<NaiveDate, DailyRow> = BTreeMap::new();
        let mut refused: Vec<RefusedDaily> = Vec::new();
        let mut all_known_at = i64::MIN;
        for back in 0..HINT_MONTHS {
            let month = first
                .checked_sub_months(Months::new(back))
                .ok_or_else(|| FeedError::Contract(format!("no month {back} before {first}")))?;
            let partition = self.partition(month)?;
            self.load(&partition, today)?;
            let Some(month) = self.months.get(&partition) else {
                return Ok(None);
            };
            if !month.complete {
                return Ok(None);
            }
            for row in month
                .refused
                .get(instrument.as_str())
                .into_iter()
                .flatten()
                .filter(|row| row.date < today)
            {
                all_known_at = all_known_at.max(row.available_at_ns);
                if row.available_at_ns <= at_ns {
                    refused.push(row.clone());
                }
            }
            let Some(rows) = month.rows.get(instrument.as_str()) else {
                continue;
            };
            for row in rows.iter().filter(|row| row.date < today) {
                all_known_at = all_known_at.max(row.available_at_ns);
                if row.available_at_ns > at_ns {
                    continue;
                }
                by_date
                    .entry(row.date)
                    .and_modify(|held| {
                        if row.revision > held.revision {
                            *held = *row;
                        }
                    })
                    .or_insert(*row);
            }
        }
        // A refused row a knowable row of its session at its revision or a
        // later one supersedes is none (a restated session reads at the newer
        // revision); of the rest, the newest session.
        let refused = refused
            .into_iter()
            .filter(|row| {
                by_date
                    .get(&row.date)
                    .is_none_or(|read| read.revision < row.revision)
            })
            .max_by_key(|row| row.date);
        Ok(Some((
            by_date.into_values().collect(),
            all_known_at,
            refused,
        )))
    }
}

/// [`LakeDailyHints::window`]'s answer: the sessions, the instant every
/// candidate is knowable from, the newest refused row; `None` = a month not
/// read whole.
type HintWindow = Option<(Vec<DailyRow>, i64, Option<RefusedDaily>)>;

/// The hint the last `HINT_SESSIONS + 1` sessions of `window` support, or
/// `None` — see [`LakeDailyHints`] for the formula.
fn daily_hint(window: &[DailyRow]) -> Result<Option<ImpactHint>, FeedError> {
    let Some(start) = window.len().checked_sub(HINT_SESSIONS + 1) else {
        return Ok(None);
    };
    let sessions = &window[start..];
    let mut total: i128 = 0;
    for row in &sessions[1..] {
        if row.volume < 0 {
            return Ok(None);
        }
        total += i128::from(row.volume);
    }
    let mean = total / HINT_SESSIONS as i128;
    let Ok(mean) = i64::try_from(mean) else {
        return Ok(None);
    };
    if mean <= 0 {
        return Ok(None);
    }
    let mut closes = Vec::with_capacity(sessions.len());
    for row in sessions {
        // A close that cannot be a price makes the window unusable, not wrong.
        let Ok(close) = Price::new(row.close, row.scale) else {
            return Ok(None);
        };
        closes.push(close);
    }
    // Mixed scales or a non-positive close: the kernel answers nothing, and
    // neither does the hint.
    let Ok(Some(rv_pct)) = realized_vol(&closes, HINT_SESSIONS) else {
        return Ok(None);
    };
    let sigma_ppm = (rv_pct / 100.0 / ANNUALIZATION_TRADING_DAYS.sqrt() * 1_000_000.0).ceil();
    if !sigma_ppm.is_finite() || sigma_ppm < 0.0 || sigma_ppm >= i64::MAX as f64 {
        return Ok(None);
    }
    let volatility = Ppm::new(sigma_ppm as i64)
        .map_err(|error| FeedError::Contract(format!("volatility hint: {error}")))?;
    Ok(Some(ImpactHint {
        volume: Qty::new(mean, 0)?,
        volatility,
    }))
}

impl ImpactHints for LakeDailyHints {
    fn hint(
        &mut self,
        instrument: &InstrumentId,
        at_ns: i64,
    ) -> Result<Option<ImpactHint>, FeedError> {
        let today = local_datetime(at_ns, market_tz(self.market)).date_naive();
        if self.settled_for != Some(today) {
            self.settled.clear();
            self.settled_for = Some(today);
        }
        let key = instrument.as_str().to_string();
        if let Some((from_ns, hint)) = self.settled.get(&key)
            && at_ns >= *from_ns
        {
            return Ok(*hint);
        }
        let Some((window, all_known_at, refused)) = self.window(instrument, today, at_ns)? else {
            // A month could not be read whole; the reads are pinned for the
            // date, so that stays true until the date changes.
            self.settled.insert(key, (i64::MIN, None));
            return Ok(None);
        };
        // The window reaches a refused session ("A refused row"): no hint,
        // said once — the reads are pinned for the date. A window whose
        // sessions all follow it reads normally.
        if let Some(refused) = refused {
            let start = window
                .len()
                .checked_sub(HINT_SESSIONS + 1)
                .map(|first| window[first].date);
            if start.is_none_or(|start| refused.date >= start) {
                self.settled.insert(key, (i64::MIN, None));
                return Err(FeedError::Bar {
                    instrument: instrument.as_str().to_string(),
                    ts_ns: refused.ts_ns,
                    revision: refused.revision,
                    reason: format!(
                        "{} (D1 {}): no impact hint while its window reaches the refused session",
                        refused.reason, refused.date
                    ),
                });
            }
        }
        let hint = daily_hint(&window)?;
        if at_ns >= all_known_at {
            // Every candidate session was knowable: nothing later today changes
            // this value, because the month reads are pinned for the date.
            self.settled.insert(key, (all_known_at, hint));
        }
        Ok(hint)
    }

    fn provenance(&self) -> Vec<PartitionPin> {
        self.reads.values().cloned().collect()
    }
}

// ─────────────────────────────────────────────────────────── the feed

/// Exactly which committed bytes one read saw.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PartitionPin {
    /// Partition below the `bars` dataset.
    pub partition: String,
    /// Generation `CURRENT` named, or `None` when nothing is committed yet.
    pub generation: Option<u64>,
    /// Schema version of that generation.
    pub schema_version: Option<String>,
    /// Commit instant of that generation.
    pub committed_at_ns: Option<i64>,
    /// Rows the generation holds (every instrument of the partition).
    pub rows: usize,
    /// Files that did not verify, `path: reason` — rows missing from this read.
    pub quarantined: Vec<String>,
    /// Why the read itself failed, when it did (then nothing was read).
    pub unreadable: Option<String>,
}

impl PartitionPin {
    fn of(partition: &str, committed: Option<&CommittedBars>) -> PartitionPin {
        PartitionPin {
            partition: partition.to_string(),
            generation: committed.map(|bars| bars.generation),
            schema_version: committed.map(|bars| bars.schema_version.clone()),
            committed_at_ns: committed.map(|bars| bars.committed_at_ns),
            rows: committed.map_or(0, |bars| bars.rows.len()),
            quarantined: committed.map_or_else(Vec::new, |bars| bars.quarantined.clone()),
            unreadable: None,
        }
    }
}

/// What one [`ShadowMarketFeed::advance`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FeedAdvance {
    /// Bars that went onto the tape.
    pub bars_released: usize,
    /// Points handed to the venue, session-close markers included.
    pub points_admitted: usize,
    /// Of those, points that carry no impact hint.
    pub hints_missing: usize,
    /// Of those, points that carry a book (module doc, "The book").
    pub points_quoted: usize,
    /// Books stated `STALE` at a point because they were older than the
    /// quote tolerance at its instant.
    pub books_past_tolerance: usize,
    /// Regular tapes whose newest book at `now` went to the venue for preflight (module doc,
    /// "The book at the order's instant"). Left out of the serialized report while zero.
    #[serde(skip_serializing_if = "is_zero")]
    pub live_books: usize,
    /// Of the points admitted, those the VI lane stated inside a VI call
    /// (module doc, "The VI lane"). Left out of the serialized report while
    /// zero, so a report without a VI reads as it did before the lane.
    #[serde(skip_serializing_if = "is_zero")]
    pub points_in_vi_call: usize,
    /// Of the points admitted, those whose VI state was unknown and whose
    /// quality says so. Left out of the serialized report while zero.
    #[serde(skip_serializing_if = "is_zero")]
    pub points_vi_unknown: usize,
    /// Session-close markers handed to the venue.
    pub markers: usize,
    /// Opening auctions handed to the venue (FIX-1021 A3, `opening_auction`). Left out of the
    /// serialized report while zero.
    #[serde(skip_serializing_if = "is_zero")]
    pub auctions: usize,
    /// Bars knowable at `now` and held back by [`MAX_BARS_PER_ADVANCE`].
    pub backlog: usize,
    /// Revisions committed after their second was already on the tape.
    pub revisions_ignored: usize,
    /// Seconds first committed after a later second was on the tape.
    pub late_bars: usize,
    /// Points dropped because the tape was already past their instant.
    pub points_behind_tape: usize,
    /// Bars the calendar could not place in a session.
    pub bars_unclassified: usize,
    /// Rows that cannot be true ([`bar_points`]).
    pub bars_malformed: usize,
    /// Generations read during this advance.
    pub partitions: Vec<PartitionPin>,
    /// What could not be read or stated, and why.
    pub degraded: Vec<String>,
}

impl FeedAdvance {
    /// Adds another feed's advance of the same step — a driver of several
    /// markets reports one advance: the counts summed, the reads and the
    /// degradations appended in feed order.
    pub fn absorb(&mut self, other: FeedAdvance) {
        self.bars_released += other.bars_released;
        self.points_admitted += other.points_admitted;
        self.hints_missing += other.hints_missing;
        self.points_quoted += other.points_quoted;
        self.books_past_tolerance += other.books_past_tolerance;
        self.live_books += other.live_books;
        self.points_in_vi_call += other.points_in_vi_call;
        self.points_vi_unknown += other.points_vi_unknown;
        self.markers += other.markers;
        self.auctions += other.auctions;
        self.backlog += other.backlog;
        self.revisions_ignored += other.revisions_ignored;
        self.late_bars += other.late_bars;
        self.points_behind_tape += other.points_behind_tape;
        self.bars_unclassified += other.bars_unclassified;
        self.bars_malformed += other.bars_malformed;
        self.partitions.extend(other.partitions);
        self.degraded.extend(other.degraded);
    }
}

/// `serde` skip predicate of the VI counters.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// One registered instrument's position on its tape — or on its NXT tape (module doc, "The
/// after-market lane").
#[derive(Debug)]
struct InstrumentTape {
    instrument: InstrumentId,
    /// The instrument's NXT tape: its points go to the venue's NXT tape
    /// ([`ShadowExecutionAdapter::observe_nxt_market`]). Only the NXT lane lays points on it.
    nxt: bool,
    /// Market-local trading date the pending seconds belong to.
    date: Option<NaiveDate>,
    /// Generation `pending` was built from (`None`: nothing committed yet).
    generation: Option<u64>,
    /// Whether `generation` has been read at all for `date`.
    loaded: bool,
    /// Seconds not yet on the tape: second → the row that became knowable first.
    pending: BTreeMap<i64, BarRow>,
    /// Seconds on the tape, with the revision that went on.
    released: BTreeMap<i64, u32>,
    /// Rows counted once as ignored revisions or late bars.
    skipped: BTreeSet<(i64, u32)>,
    /// Instant of the last point handed to the venue.
    last_at_ns: Option<i64>,
    /// The session close of `date`, resolved once per date.
    close: Option<(NaiveDate, SessionClose)>,
    /// The date whose opening auction is on the tape ([`opening_auction`], FIX-1021 A3).
    auction_on: Option<NaiveDate>,
    /// Every point handed to the venue, chained ([`ShadowMarketFeed::tape_digest`]).
    digest: Sha256,
}

/// Where a tape stands against its date's session close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionClose {
    /// The session completes at this instant; its marker is not on the tape yet.
    At(i64),
    /// The marker is on the tape, or the tape was already past the close.
    Marked,
    /// Not a trading day, or the calendar has no verdict for it: no marker.
    NoSession,
}

impl InstrumentTape {
    fn new(instrument: InstrumentId) -> InstrumentTape {
        InstrumentTape {
            instrument,
            nxt: false,
            date: None,
            generation: None,
            loaded: false,
            pending: BTreeMap::new(),
            released: BTreeMap::new(),
            skipped: BTreeSet::new(),
            last_at_ns: None,
            close: None,
            auction_on: None,
            digest: Sha256::new(),
        }
    }

    /// `instrument`'s NXT tape: the NXT lane's points, handed to the venue's NXT tape.
    fn nxt(instrument: InstrumentId) -> InstrumentTape {
        InstrumentTape {
            nxt: true,
            ..InstrumentTape::new(instrument)
        }
    }

    /// Rebuilds the pending seconds from one committed generation of `date`.
    fn load(
        &mut self,
        date: NaiveDate,
        committed: Option<&CommittedBars>,
        report: &mut FeedAdvance,
    ) {
        if self.date != Some(date) {
            self.date = Some(date);
            self.released.clear();
            self.skipped.clear();
        }
        self.loaded = true;
        self.generation = committed.map(|bars| bars.generation);
        let last_released = self.released.keys().next_back().copied();
        let mut pending: BTreeMap<i64, BarRow> = BTreeMap::new();
        for row in committed
            .iter()
            .flat_map(|bars| bars.rows.iter())
            .filter(|row| row.instrument_id == self.instrument.as_str())
        {
            if let Some(revision) = self.released.get(&row.ts_ns) {
                if row.revision != *revision && self.skipped.insert((row.ts_ns, row.revision)) {
                    report.revisions_ignored += 1;
                }
                continue;
            }
            if last_released.is_some_and(|last| row.ts_ns < last) {
                if self.skipped.insert((row.ts_ns, row.revision)) {
                    report.late_bars += 1;
                }
                continue;
            }
            let first = |row: &BarRow| (row.pit_available_at_ns, row.revision);
            match pending.entry(row.ts_ns) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(row.clone());
                }
                std::collections::btree_map::Entry::Occupied(mut slot) => {
                    if first(row) < first(slot.get()) {
                        slot.insert(row.clone());
                    }
                }
            }
        }
        self.pending = pending;
    }

    /// The instant a pending second may enter the tape: when its row became
    /// knowable, and never before the second ended.
    fn knowable_at(row: &BarRow) -> Option<i64> {
        row.ts_ns
            .checked_add(SECOND_NS)
            .map(|end| end.max(row.pit_available_at_ns))
    }

    /// Hands one point to the venue unless the tape is already past it.
    fn admit(
        &mut self,
        adapter: &mut ShadowExecutionAdapter,
        snapshot: MarketSnapshot,
        report: &mut FeedAdvance,
    ) -> Result<bool, FeedError> {
        if self.last_at_ns.is_some_and(|last| snapshot.at_ns() <= last) {
            report.points_behind_tape += 1;
            return Ok(false);
        }
        if self.nxt {
            adapter.observe_nxt_market(&self.instrument, snapshot)?;
        } else {
            adapter.observe_market(&self.instrument, snapshot)?;
        }
        self.last_at_ns = Some(snapshot.at_ns());
        chain_point(&mut self.digest, &snapshot);
        report.points_admitted += 1;
        Ok(true)
    }
}

/// Adds one point to a tape digest: every field the fill models and preflight
/// read, length-framed, an absent field as an empty part (so a missing hint and
/// a zero never read alike).
fn chain_point(digest: &mut Sha256, snapshot: &MarketSnapshot) {
    let point = snapshot.point();
    let trade = point.trade();
    let book = snapshot.book();
    let parts = [
        point.at_ns().to_string(),
        point.session().code().to_string(),
        snapshot.quality().code().to_string(),
        book.map_or_else(String::new, |(book, _)| book.bid().raw().to_string()),
        book.map_or_else(String::new, |(book, _)| book.ask().raw().to_string()),
        book.map_or_else(String::new, |(book, _)| book.ask().scale().to_string()),
        book.map_or_else(String::new, |(book, _)| book.bid_size().raw().to_string()),
        book.map_or_else(String::new, |(book, _)| book.ask_size().raw().to_string()),
        book.map_or_else(String::new, |(book, _)| book.quality().code().to_string()),
        book.map_or_else(String::new, |(_, observed_at_ns)| {
            observed_at_ns.to_string()
        }),
        trade.map_or_else(String::new, |trade| trade.price().raw().to_string()),
        trade.map_or_else(String::new, |trade| trade.price().scale().to_string()),
        trade.map_or_else(String::new, |trade| trade.size().raw().to_string()),
        trade.map_or_else(String::new, |trade| trade.origin().code().to_string()),
        point
            .volume_hint()
            .map_or_else(String::new, |hint| hint.raw().to_string()),
        point
            .volatility_hint()
            .map_or_else(String::new, |hint| hint.get().to_string()),
    ];
    for part in parts {
        digest.update(part.len().to_string().as_bytes());
        digest.update(b":");
        digest.update(part.as_bytes());
    }
}

/// The instant `market`'s session on `date` completes, or `None` when the
/// calendar says `date` is not a trading day.
fn session_close_ns(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    date: NaiveDate,
) -> Result<Option<i64>, FeedError> {
    let tz = market_tz(market);
    let local = |hour: u32, minute: u32| -> Result<i64, FeedError> {
        let naive = date
            .and_hms_opt(hour, minute, 0)
            .ok_or_else(|| FeedError::Contract(format!("{date} {hour}:{minute} does not exist")))?;
        tz.from_local_datetime(&naive)
            .single()
            .and_then(|at| at.timestamp_nanos_opt())
            .ok_or_else(|| {
                FeedError::Contract(format!("{date} {hour}:{minute} is not one instant"))
            })
    };
    let noon = local(12, 0)?;
    let Some(_) = calendar
        .trading_day(noon)
        .map_err(|error| FeedError::Contract(format!("calendar: {error}")))?
    else {
        return Ok(None);
    };
    let complete = calendar
        .session_hours(date)
        .map_err(|error| FeedError::Contract(format!("calendar: {error}")))?
        .session_complete;
    local(u32::from(complete.hour()), u32::from(complete.minute())).map(Some)
}

/// Hands the venue every regular tape's newest book knowable at `now_ns` (module doc, "The book
/// at the order's instant"): one the reader answers is admitted with its instant, one it answers
/// none for is forgotten (preflight reads the point's), one it cannot read is forgotten and
/// reported.
fn live_books(
    book: &mut Book,
    tapes: &BTreeMap<String, InstrumentTape>,
    market: MarketId,
    adapter: &mut ShadowExecutionAdapter,
    now_ns: i64,
    report: &mut FeedAdvance,
) {
    for tape in tapes.values().filter(|tape| !tape.nxt) {
        let instrument = &tape.instrument;
        match book.live.quote(market, instrument.as_str(), now_ns) {
            Ok(Some(quote)) => {
                adapter.admit_live_book(instrument, quote, now_ns);
                report.live_books += 1;
            }
            Ok(None) => adapter.forget_live_book(instrument),
            Err(error) => {
                adapter.forget_live_book(instrument);
                report.degraded.push(format!(
                    "the newest book of {} at {now_ns}: {error}",
                    instrument.as_str()
                ));
            }
        }
    }
}

/// The collector's book on the tape (module doc, "The book").
struct Book {
    quotes: Box<dyn QuoteSource + Send>,
    /// The second reader of the same dataset, asked only at each advance's `now` (module doc,
    /// "The book at the order's instant"): its instants only move forward, so it never decodes a
    /// partition again for an earlier one, as the points' reader would.
    live: Box<dyn QuoteSource + Send>,
    /// The deployment's quote tolerance (`StaleThresholds::quote_ns`).
    max_age_ns: i64,
    /// Instruments whose book could not be read in this advance: reported
    /// once, and not asked for again until the next advance — their points
    /// carry none.
    unread: BTreeSet<String>,
}

/// The book one point carries.
struct Stated {
    book: QuoteSnapshot,
    /// The book's own event instant: what preflight dates the quote at.
    observed_at_ns: i64,
    /// Older than the tolerance at the point, so stated `STALE` there.
    aged: bool,
}

impl Book {
    /// The book a point of `instrument` at `at_ns` carries, when there is
    /// one. `scale` is the bar's price scale, which a point's book shares.
    fn at(
        &mut self,
        market: MarketId,
        instrument: &InstrumentId,
        scale: u8,
        at_ns: i64,
    ) -> Result<Option<Stated>, FeedError> {
        if self.unread.contains(instrument.as_str()) {
            return Ok(None);
        }
        let stated = self.state(market, instrument, scale, at_ns);
        if stated.is_err() {
            self.unread.insert(instrument.as_str().to_string());
        }
        stated
    }

    /// [`Book::at`], asked.
    fn state(
        &mut self,
        market: MarketId,
        instrument: &InstrumentId,
        scale: u8,
        at_ns: i64,
    ) -> Result<Option<Stated>, FeedError> {
        let refuse = |reason: String| FeedError::Book {
            instrument: instrument.as_str().to_string(),
            at_ns,
            reason,
        };
        let Some(quote) = self
            .quotes
            .quote(market, instrument.as_str(), at_ns)
            .map_err(|error| refuse(error.to_string()))?
        else {
            return Ok(None);
        };
        if quote.bid().scale() != scale {
            return Err(refuse(format!(
                "the book states prices at scale {}, the bar at {scale}",
                quote.bid().scale()
            )));
        }
        // The quote's freshness clock (owner decision 2026-10-08, lead
        // 2026-10-08 (가); `composition/quotes.rs` "Which clock the age is
        // judged on"): a REST snapshot queried a moment ago is the current
        // book — an old event time only says it has not changed — so the fill
        // model may price on it and check 13 holds it to the age the planner
        // judged. A streamed book's freshness is its event time, as before.
        let aged = at_ns.saturating_sub(quote.as_of_ns()) > self.max_age_ns;
        let quality = if aged {
            Quality::Stale
        } else {
            quote.quality()
        };
        QuoteSnapshot::new(
            quote.bid(),
            quote.ask(),
            quote.bid_size(),
            quote.ask_size(),
            quality,
        )
        .map(|book| {
            Some(Stated {
                book,
                observed_at_ns: quote.as_of_ns(),
                aged,
            })
        })
        .map_err(|error| refuse(error.to_string()))
    }
}

/// Lake S1 bars → [`ShadowExecutionAdapter::observe_market`], for the
/// instruments registered with it.
pub struct ShadowMarketFeed {
    root: PathBuf,
    market: MarketId,
    buckets: u16,
    calendar: Arc<dyn MarketCalendar + Send + Sync>,
    hints: Box<dyn ImpactHints + Send>,
    /// The book on the points; `None`: the tape states none.
    book: Option<Book>,
    tapes: BTreeMap<String, InstrumentTape>,
    /// The generation each S1 partition of `reads_date` was last read at.
    reads: BTreeMap<String, PartitionPin>,
    reads_date: Option<NaiveDate>,
    /// The after-market lane (module doc).
    extended: ExtendedLane,
}

/// The after-market lane's state (module doc, "The after-market lane").
#[derive(Default)]
struct ExtendedLane {
    /// The instruments it feeds ([`ShadowMarketFeed::set_extended_instruments`]).
    instruments: BTreeSet<String>,
    /// KRX's after-market and the US sessions: [`TAPE_EXT_DATASET`] onto the
    /// instruments' own tapes.
    rest: LaneReads,
    /// NXT's pre- and after-market: [`NXT_DATASET`] (KR only) onto the
    /// instruments' NXT tapes.
    nxt: LaneReads,
    /// Instrument → its NXT tape, made the first time the NXT lane feeds it.
    nxt_tapes: BTreeMap<String, InstrumentTape>,
}

/// What one extended dataset's lane has read and laid (module doc, "The
/// after-market lane").
#[derive(Default)]
struct LaneReads {
    /// The date its reads are of, and when (Unix ns) it last looked.
    date: Option<NaiveDate>,
    read_at_ns: Option<i64>,
    /// Bucket partition → its generation read and its rows of registered
    /// instruments.
    buckets: BTreeMap<String, (u64, i64, Vec<BarRow>)>,
    /// Instrument → the last minute it took onto the tape.
    admitted: BTreeMap<String, i64>,
    /// `(instrument, window close)` whose marker is on the tape.
    marked: BTreeSet<(String, i64)>,
}

impl LaneReads {
    /// Whether the lane of `windows` (one date's) reads at `now_ns`: `None`
    /// before the first of them opened, else whether its buckets are due a
    /// look ([`EXT_REFRESH_NS`]). A new date starts the reads afresh.
    fn open(&mut self, windows: &[ExtendedWindow], date: NaiveDate, now_ns: i64) -> Option<bool> {
        let first_open = windows.iter().map(|window| window.open_ns).min()?;
        if now_ns < first_open {
            return None;
        }
        if self.date != Some(date) {
            self.date = Some(date);
            self.read_at_ns = None;
            self.buckets.clear();
            self.admitted.clear();
        }
        let due = self
            .read_at_ns
            .is_none_or(|at| now_ns.saturating_sub(at) >= EXT_REFRESH_NS);
        if due {
            self.read_at_ns = Some(now_ns);
        }
        Some(due)
    }

    /// Re-reads `dataset`'s M1 buckets of `market` on `date` under `root`
    /// whose `CURRENT` moved, keeping the rows of `registered` instruments.
    fn refresh(
        &mut self,
        root: &Path,
        market: MarketId,
        dataset: &'static str,
        date: NaiveDate,
        registered: &BTreeMap<String, InstrumentTape>,
        report: &mut FeedAdvance,
    ) {
        let dir = root
            .join(dataset)
            .join(format!("market={}", market.code()))
            .join("tf=M1")
            .join(format!("date={date}"));
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                report.degraded.push(format!("{}: {error}", dir.display()));
                return;
            }
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("bucket=") {
                continue;
            }
            let partition = format!("market={}/tf=M1/date={date}/{name}", market.code());
            let current = std::fs::read_to_string(entry.path().join("CURRENT"))
                .ok()
                .and_then(|text| text.trim().parse::<u64>().ok());
            let Some(current) = current else {
                continue;
            };
            if self
                .buckets
                .get(&partition)
                .is_some_and(|(generation, ..)| *generation == current)
            {
                continue;
            }
            match read_committed_bars_in(root, dataset, &partition, EXT_MAX_BUCKET_ROWS) {
                Ok(Some(committed)) => {
                    if !committed.quarantined.is_empty() {
                        report.degraded.push(format!(
                            "{dataset}/{partition}: quarantined {}",
                            committed.quarantined.join(", ")
                        ));
                    }
                    let rows = committed
                        .rows
                        .into_iter()
                        .filter(|row| registered.contains_key(&row.instrument_id))
                        .collect();
                    self.buckets.insert(
                        partition,
                        (committed.generation, committed.committed_at_ns, rows),
                    );
                }
                Ok(None) => {}
                Err(error) => report
                    .degraded
                    .push(format!("{dataset}/{partition}: {error}")),
            }
        }
    }

    /// Lays the lane's minutes of every `lane` instrument knowable at `now_ns`
    /// onto its tape in `tapes`: of each minute inside one of `windows` the
    /// highest revision received by now, the minute ended by then, after the
    /// last one taken, four [`SessionPhase::AfterMarket`] points at
    /// [`EXT_POINT_OFFSETS_NS`]; then a price-less `CLOSED` marker at the
    /// close of every window that closed, for each instrument that printed in
    /// it.
    #[allow(clippy::too_many_arguments)]
    fn release(
        &mut self,
        tapes: &mut BTreeMap<String, InstrumentTape>,
        hints: &mut dyn ImpactHints,
        adapter: &mut ShadowExecutionAdapter,
        windows: &[ExtendedWindow],
        lane: &[String],
        now_ns: i64,
        report: &mut FeedAdvance,
    ) -> Result<(), FeedError> {
        for key in lane {
            // The highest revision of each minute received by now, the minute
            // ended by then, inside a window, after the last one taken.
            let after = self.admitted.get(key).copied();
            let mut best: BTreeMap<i64, &BarRow> = BTreeMap::new();
            for (_, committed_at, rows) in self.buckets.values() {
                for row in rows.iter().filter(|row| row.instrument_id == *key) {
                    let received = row.ingested_at_ns.unwrap_or(*committed_at);
                    if after.is_some_and(|last| row.ts_ns <= last)
                        || row.ts_ns.saturating_add(MINUTE_NS) > now_ns
                        || received > now_ns
                        || !windows.iter().any(|window| window.contains(row.ts_ns))
                    {
                        continue;
                    }
                    if best
                        .get(&row.ts_ns)
                        .is_none_or(|kept| kept.revision < row.revision)
                    {
                        best.insert(row.ts_ns, row);
                    }
                }
            }
            let rows: Vec<BarRow> = best.into_values().cloned().collect();
            let Some(tape) = tapes.get_mut(key) else {
                continue;
            };
            for row in rows {
                self.admitted.insert(key.clone(), row.ts_ns);
                let mut point_hints = [None; POINTS_PER_BAR];
                for (hint, offset) in point_hints.iter_mut().zip(EXT_POINT_OFFSETS_NS) {
                    let at_ns = row.ts_ns.saturating_add(offset);
                    *hint = match hints.hint(&tape.instrument, at_ns) {
                        Ok(hint) => hint,
                        Err(error) => {
                            report.degraded.push(error.to_string());
                            None
                        }
                    };
                }
                let points = match bar_points_at(
                    &row,
                    SessionPhase::AfterMarket,
                    &point_hints,
                    &[None; POINTS_PER_BAR],
                    &EXT_POINT_OFFSETS_NS,
                ) {
                    Ok(points) => points,
                    Err(error) => {
                        report.bars_malformed += 1;
                        report.degraded.push(error.to_string());
                        continue;
                    }
                };
                report.bars_released += 1;
                for snapshot in points {
                    if tape.admit(adapter, snapshot, report)? {
                        report.hints_missing +=
                            usize::from(snapshot.point().volume_hint().is_none());
                    }
                }
            }
        }
        // A closed window: a marker for every lane instrument that printed in
        // it, so an order for that session expires on the tape.
        for window in windows.iter().filter(|window| now_ns >= window.close_ns) {
            for key in lane {
                let printed = self
                    .admitted
                    .get(key)
                    .is_some_and(|last| window.contains(*last));
                if !printed || self.marked.contains(&(key.clone(), window.close_ns)) {
                    continue;
                }
                self.marked.insert((key.clone(), window.close_ns));
                let Some(tape) = tapes.get_mut(key) else {
                    continue;
                };
                let marker = MarketPoint::new(
                    window.close_ns,
                    None,
                    None,
                    SessionPhase::Closed,
                    None,
                    None,
                    None,
                )
                .map_err(|error| FeedError::Contract(format!("after-market marker: {error}")))?;
                if tape.admit(
                    adapter,
                    MarketSnapshot::new(marker, Quality::Healthy),
                    report,
                )? {
                    report.markers += 1;
                }
            }
        }
        Ok(())
    }
}

impl ShadowMarketFeed {
    /// A feed of `market`'s S1 bars under the canonical lake `root`, placed in
    /// sessions by `calendar` (the boot table the runtime reads its `D1`/`W1`
    /// lanes against) and hinted by `hints`. Partitions are bucketed as the
    /// streaming pipeline writes them ([`INTRADAY_DEFAULT_BUCKETS`]).
    ///
    /// # Errors
    ///
    /// [`FeedError::Contract`] when the calendar describes another market.
    pub fn new(
        root: impl Into<PathBuf>,
        market: MarketId,
        calendar: Arc<dyn MarketCalendar + Send + Sync>,
        hints: Box<dyn ImpactHints + Send>,
    ) -> Result<ShadowMarketFeed, FeedError> {
        ShadowMarketFeed::with_buckets(root, market, calendar, hints, INTRADAY_DEFAULT_BUCKETS)
    }

    /// [`ShadowMarketFeed::new`] for a lake whose writer uses `buckets` hash
    /// buckets per intraday partition (`PipelineConfig::bucket_count`).
    ///
    /// # Errors
    ///
    /// [`FeedError::Contract`] when the calendar describes another market, or
    /// `buckets` is outside `1..=MAX_BUCKETS` (no writer can have used it).
    pub fn with_buckets(
        root: impl Into<PathBuf>,
        market: MarketId,
        calendar: Arc<dyn MarketCalendar + Send + Sync>,
        hints: Box<dyn ImpactHints + Send>,
        buckets: u16,
    ) -> Result<ShadowMarketFeed, FeedError> {
        if buckets == 0 || buckets > MAX_BUCKETS {
            return Err(FeedError::Contract(format!(
                "{buckets} buckets per partition is outside 1..={MAX_BUCKETS}"
            )));
        }
        if calendar.market() != market {
            return Err(FeedError::Contract(format!(
                "a {} calendar cannot place {} bars",
                calendar.market().code(),
                market.code()
            )));
        }
        Ok(ShadowMarketFeed {
            root: root.into(),
            market,
            buckets,
            calendar,
            hints,
            book: None,
            tapes: BTreeMap::new(),
            reads: BTreeMap::new(),
            reads_date: None,
            extended: ExtendedLane::default(),
        })
    }

    /// The feed with the collector's book on its points (module doc, "The
    /// book"): each point carries what `quotes` answers at its instant —
    /// `LakeQuotes` over the `quotes` dataset in a deployment, the runner's
    /// own reader — stated `STALE` where it is older than `max_age_ns`, the
    /// deployment's quote tolerance (`StaleThresholds::quote_ns`); and each
    /// advance hands the venue every regular tape's newest book at its `now`
    /// from `live`, a second reader of the same dataset (module doc, "The book
    /// at the order's instant").
    ///
    /// # Errors
    ///
    /// [`FeedError::Contract`] for a tolerance that is not positive.
    pub fn with_book(
        mut self,
        quotes: Box<dyn QuoteSource + Send>,
        live: Box<dyn QuoteSource + Send>,
        max_age_ns: i64,
    ) -> Result<ShadowMarketFeed, FeedError> {
        if max_age_ns <= 0 {
            return Err(FeedError::Contract(format!(
                "a book's age tolerance of {max_age_ns} ns is not positive"
            )));
        }
        self.book = Some(Book {
            quotes,
            live,
            max_age_ns,
            unread: BTreeSet::new(),
        });
        Ok(self)
    }

    /// The market whose bars this feed reads.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// The instruments the after-market lane feeds from the next advance —
    /// the ones the venue holds or works an order in (module doc, "The
    /// after-market lane"); only registered ones are fed.
    pub fn set_extended_instruments(&mut self, instruments: BTreeSet<String>) {
        self.extended.instruments = instruments;
    }

    /// Starts feeding `instrument`. From the next [`ShadowMarketFeed::advance`]
    /// its committed seconds of the day so far enter the tape (a catch-up), then
    /// each new second as it becomes knowable. Returns whether it is new.
    pub fn register(&mut self, instrument: InstrumentId) -> bool {
        let key = instrument.as_str().to_string();
        if self.tapes.contains_key(&key) {
            return false;
        }
        self.tapes.insert(key, InstrumentTape::new(instrument));
        true
    }

    /// Whether `instrument` is registered.
    pub fn is_registered(&self, instrument: &InstrumentId) -> bool {
        self.tapes.contains_key(instrument.as_str())
    }

    /// Instant of the last point this feed handed the venue for `instrument`.
    pub fn last_point_ns(&self, instrument: &InstrumentId) -> Option<i64> {
        self.tapes
            .get(instrument.as_str())
            .and_then(|tape| tape.last_at_ns)
    }

    /// `sha256` over every point this feed handed the venue for `instrument`,
    /// in order, its book included; `None` for an instrument that is not
    /// registered.
    ///
    /// The auction fields are not chained: this feed never states an auction
    /// price.
    pub fn tape_digest(&self, instrument: &InstrumentId) -> Option<String> {
        self.tapes
            .get(instrument.as_str())
            .map(|tape| hex::encode(tape.digest.clone().finalize()))
    }

    /// Instant of the last point this feed handed the venue's NXT tape for
    /// `instrument` (module doc, "The after-market lane"); `None` before the
    /// NXT lane fed it.
    pub fn nxt_last_point_ns(&self, instrument: &InstrumentId) -> Option<i64> {
        self.extended
            .nxt_tapes
            .get(instrument.as_str())
            .and_then(|tape| tape.last_at_ns)
    }

    /// [`ShadowMarketFeed::tape_digest`] of `instrument`'s NXT tape; `None`
    /// before the NXT lane fed it.
    pub fn nxt_tape_digest(&self, instrument: &InstrumentId) -> Option<String> {
        self.extended
            .nxt_tapes
            .get(instrument.as_str())
            .map(|tape| hex::encode(tape.digest.clone().finalize()))
    }

    /// The generation every partition this feed and its hint source read for
    /// the current date was last read at, S1 first. Every read as it happens
    /// is in [`FeedAdvance::partitions`].
    pub fn provenance(&self) -> Vec<PartitionPin> {
        let mut pins: Vec<PartitionPin> = self.reads.values().cloned().collect();
        pins.extend(self.hints.provenance());
        pins
    }

    /// The S1 partition `instrument`'s bars of `date` are committed to.
    fn partition(&self, date: NaiveDate, instrument: &InstrumentId) -> Result<String, FeedError> {
        let domain = bars_partition_bucketed(
            self.market,
            Timeframe::S1,
            &date.to_string(),
            instrument.as_str(),
            self.buckets,
        )
        .map_err(|error| {
            FeedError::Contract(format!(
                "S1 partition of {} on {date}: {error}",
                instrument.as_str()
            ))
        })?;
        stock_lake::layout::from_domain_partition(BARS_DATASET, &domain).map_err(|error| {
            FeedError::Lake {
                partition: domain,
                reason: error.to_string(),
            }
        })
    }

    /// The generation `CURRENT` names for `partition` now.
    fn current(&self, partition: &str) -> Result<Option<u64>, FeedError> {
        let lake = |error: stock_lake::LakeError| FeedError::Lake {
            partition: partition.to_string(),
            reason: error.to_string(),
        };
        let dir =
            stock_lake::layout::partition_dir(&self.root, BARS_DATASET, partition).map_err(lake)?;
        stock_lake::layout::read_current(&dir).map_err(lake)
    }

    /// Brings the venue's tape of every registered instrument up to `now`.
    ///
    /// Re-reads a partition only when its `CURRENT` moved (a live writer
    /// committed) or the trading date changed; releases, in instrument order,
    /// every second knowable at `now` in second order, at most
    /// [`MAX_BARS_PER_ADVANCE`] in all; then adds the session-close marker of
    /// every instrument whose session is complete and whose earlier seconds are
    /// all on the tape. A partition that cannot be read, a hint source that
    /// cannot be read and a row that cannot be true are recorded in the report
    /// and skipped — the other instruments move on.
    ///
    /// # Errors
    ///
    /// [`FeedError`] when the venue refuses a point (a defect: the feed keeps
    /// every instrument's tape strictly ascending) or an instant cannot be
    /// computed.
    pub fn advance(
        &mut self,
        adapter: &mut ShadowExecutionAdapter,
        now: Time,
    ) -> Result<FeedAdvance, FeedError> {
        let mut report = FeedAdvance::default();
        let date = local_datetime(now.unix_ns, market_tz(self.market)).date_naive();
        self.refresh(date, &mut report);
        if let Some(book) = self.book.as_mut() {
            book.unread.clear();
        }

        let calendar = Arc::clone(&self.calendar);
        let market = self.market;
        let mut budget = MAX_BARS_PER_ADVANCE;
        for tape in self.tapes.values_mut() {
            release(
                tape,
                now.unix_ns,
                &mut budget,
                adapter,
                Sources {
                    market,
                    calendar: &*calendar,
                    hints: &mut *self.hints,
                    book: self.book.as_mut(),
                },
                &mut report,
            )?;
            close_session(tape, now.unix_ns, market, adapter, &*calendar, &mut report)?;
        }
        if let Some(book) = self.book.as_mut() {
            live_books(book, &self.tapes, market, adapter, now.unix_ns, &mut report);
        }
        // O-30: the calendar's phase now — a broker order's session on a tape with no point
        // yet (`ShadowExecutionAdapter::note_session_phase`); none when the calendar has no
        // answer, and such an order waits.
        adapter.note_session_phase(
            calendar
                .session_state(now.unix_ns)
                .ok()
                .map(|state| (phase_of(state), now.unix_ns)),
        );
        self.advance_extended(adapter, now.unix_ns, &mut report)?;
        Ok(report)
    }

    /// The after-market lane's step at `now_ns` (module doc): the day's
    /// windows to the venue, the lane's minutes knowable by now onto the
    /// tape, and the markers of the windows that closed.
    fn advance_extended(
        &mut self,
        adapter: &mut ShadowExecutionAdapter,
        now_ns: i64,
        report: &mut FeedAdvance,
    ) -> Result<(), FeedError> {
        let date = local_datetime(now_ns, market_tz(self.market)).date_naive();
        let windows: Vec<super::extended_hours::ExtendedWindow> =
            super::extended_hours::sessions_of(self.market)
                .iter()
                .filter_map(|session| {
                    super::extended_hours::window(&*self.calendar, *session, date)
                })
                .collect();
        adapter.note_extended_windows(windows.clone());
        // FIX-1021 A3: the day's pre-open order window, where a regular-session DAY limit rests
        // for the opening auction.
        adapter.note_pre_open_window(super::extended_hours::pre_open_window(&*self.calendar, date));
        let lane: Vec<String> = self
            .extended
            .instruments
            .iter()
            .filter(|key| self.tapes.contains_key(*key))
            .cloned()
            .collect();
        if windows.is_empty() || lane.is_empty() {
            return Ok(());
        }
        // KRX's after-market and the US sessions on the instrument's own tape, NXT's pre- and
        // after-market on its NXT tape (D7): KRX's after-market overlaps NXT's and a tape only
        // moves forward, and NXT's after-market window holds KRX's closing-price minutes, which
        // are no after-market print.
        let (nxt_windows, rest_windows): (Vec<_>, Vec<_>) =
            windows.into_iter().partition(|w| w.session.is_nxt());
        if let Some(refresh) = self.extended.rest.open(&rest_windows, date, now_ns) {
            if refresh {
                self.extended.rest.refresh(
                    &self.root,
                    self.market,
                    TAPE_EXT_DATASET,
                    date,
                    &self.tapes,
                    report,
                );
            }
            self.extended.rest.release(
                &mut self.tapes,
                &mut *self.hints,
                adapter,
                &rest_windows,
                &lane,
                now_ns,
                report,
            )?;
        }
        if let Some(refresh) = self.extended.nxt.open(&nxt_windows, date, now_ns) {
            if refresh {
                self.extended.nxt.refresh(
                    &self.root,
                    self.market,
                    NXT_DATASET,
                    date,
                    &self.tapes,
                    report,
                );
            }
            for key in &lane {
                if let Some(tape) = self.tapes.get(key) {
                    self.extended
                        .nxt_tapes
                        .entry(key.clone())
                        .or_insert_with(|| InstrumentTape::nxt(tape.instrument.clone()));
                }
            }
            self.extended.nxt.release(
                &mut self.extended.nxt_tapes,
                &mut *self.hints,
                adapter,
                &nxt_windows,
                &lane,
                now_ns,
                report,
            )?;
        }
        Ok(())
    }

    /// Re-reads, per partition, what changed since the last advance.
    fn refresh(&mut self, date: NaiveDate, report: &mut FeedAdvance) {
        if self.reads_date != Some(date) {
            self.reads.clear();
            self.reads_date = Some(date);
        }
        let mut by_partition: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (key, tape) in &self.tapes {
            match self.partition(date, &tape.instrument) {
                Ok(partition) => by_partition.entry(partition).or_default().push(key.clone()),
                Err(error) => report.degraded.push(error.to_string()),
            }
        }
        for (partition, keys) in by_partition {
            let current = match self.current(&partition) {
                Ok(current) => current,
                Err(error) => {
                    report.degraded.push(error.to_string());
                    continue;
                }
            };
            let stale: Vec<String> = keys
                .into_iter()
                .filter(|key| {
                    self.tapes.get(key).is_some_and(|tape| {
                        tape.date != Some(date) || !tape.loaded || tape.generation != current
                    })
                })
                .collect();
            if stale.is_empty() {
                continue;
            }
            let committed = match current {
                None => None,
                Some(_) => match read_committed_bars(&self.root, &partition) {
                    Ok(committed) => committed,
                    Err(error) => {
                        report.degraded.push(
                            FeedError::Lake {
                                partition: partition.clone(),
                                reason: error.to_string(),
                            }
                            .to_string(),
                        );
                        continue;
                    }
                },
            };
            let pin = PartitionPin::of(&partition, committed.as_ref());
            if !pin.quarantined.is_empty() {
                report.degraded.push(format!(
                    "{partition} generation {:?} quarantined {} file(s)",
                    pin.generation,
                    pin.quarantined.len()
                ));
            }
            self.reads.insert(partition.clone(), pin.clone());
            report.partitions.push(pin);
            for key in stale {
                if let Some(tape) = self.tapes.get_mut(&key) {
                    tape.load(date, committed.as_ref(), report);
                }
            }
        }
    }
}

/// What a released bar's points are stated from besides the bar.
struct Sources<'a> {
    market: MarketId,
    calendar: &'a dyn MarketCalendar,
    hints: &'a mut dyn ImpactHints,
    book: Option<&'a mut Book>,
}

/// Releases `tape`'s knowable seconds, in order, within `budget`.
fn release(
    tape: &mut InstrumentTape,
    now_ns: i64,
    budget: &mut usize,
    adapter: &mut ShadowExecutionAdapter,
    mut sources: Sources<'_>,
    report: &mut FeedAdvance,
) -> Result<(), FeedError> {
    loop {
        let Some((&ts, row)) = tape.pending.first_key_value() else {
            return Ok(());
        };
        let knowable = InstrumentTape::knowable_at(row)
            .ok_or_else(|| FeedError::bar(row, "second end leaves i64"))?;
        if knowable > now_ns {
            // In-order release: a later second never overtakes this one.
            return Ok(());
        }
        if *budget == 0 {
            report.backlog += tape
                .pending
                .values()
                .filter(|row| InstrumentTape::knowable_at(row).is_some_and(|at| at <= now_ns))
                .count();
            return Ok(());
        }
        *budget -= 1;
        let Some(mut row) = tape.pending.remove(&ts) else {
            return Ok(());
        };
        tape.released.insert(ts, row.revision);
        // Prices at the market's one scale before the book is looked up at
        // it (`composition/source.rs`, "One price scale per market"): the
        // quote reader answers at that scale, whatever decimals a frame had.
        if let Err(error) = at_market_scale(&mut row) {
            report.bars_malformed += 1;
            report
                .degraded
                .push(FeedError::bar(&row, error.to_string()).to_string());
            continue;
        }
        let session = match sources.calendar.session_state(ts) {
            Ok(state) => phase_of(state),
            Err(error) => {
                report.bars_unclassified += 1;
                report
                    .degraded
                    .push(FeedError::bar(&row, format!("calendar: {error}")).to_string());
                continue;
            }
        };
        let mut point_hints = [None; POINTS_PER_BAR];
        let mut point_books = [None; POINTS_PER_BAR];
        let mut point_vi = [PointVi::Unstated; POINTS_PER_BAR];
        for (((hint, book), vi), offset) in point_hints
            .iter_mut()
            .zip(point_books.iter_mut())
            .zip(point_vi.iter_mut())
            .zip(POINT_OFFSETS_NS)
        {
            let at_ns = ts
                .checked_add(offset)
                .ok_or_else(|| FeedError::bar(&row, "point instant leaves i64"))?;
            *hint = match sources.hints.hint(&tape.instrument, at_ns) {
                Ok(hint) => hint,
                Err(error) => {
                    report.degraded.push(error.to_string());
                    None
                }
            };
            let Some(source) = sources.book.as_deref_mut() else {
                continue;
            };
            if session == SessionPhase::Regular {
                *vi = PointVi::of(source.quotes.vi(
                    sources.market,
                    tape.instrument.as_str(),
                    at_ns,
                ));
            }
            *book = match source.at(sources.market, &tape.instrument, row.price_scale, at_ns) {
                Ok(Some(stated)) => {
                    report.books_past_tolerance += usize::from(stated.aged);
                    Some((stated.book, stated.observed_at_ns))
                }
                Ok(None) => None,
                Err(error) => {
                    report.degraded.push(error.to_string());
                    None
                }
            };
        }
        let points = match bar_points(&row, session, &point_hints, &point_books) {
            Ok(points) => points,
            Err(error) => {
                report.bars_malformed += 1;
                report.degraded.push(error.to_string());
                continue;
            }
        };
        report.bars_released += 1;
        // FIX-1021 A3: the session's opening second lays its opening auction just before it —
        // the second the regular session begins at, never the first one a feed joined late sees.
        if !tape.nxt
            && session == SessionPhase::Regular
            && let Some(date) = tape.date
            && tape.auction_on != Some(date)
            && ts
                .checked_sub(1)
                .and_then(|before| sources.calendar.session_state(before).ok())
                .is_some_and(|before| before != SessionState::Regular)
        {
            tape.auction_on = Some(date);
            let auction = opening_auction(&row, points[0].quality())?;
            if tape.admit(adapter, auction, report)? {
                report.auctions += 1;
            }
        }
        for (snapshot, vi) in points.into_iter().zip(point_vi) {
            let snapshot = vi.restate(snapshot)?;
            if tape.admit(adapter, snapshot, report)? {
                report.hints_missing += usize::from(snapshot.point().volume_hint().is_none());
                report.points_quoted += usize::from(snapshot.point().quote().is_some());
                report.points_in_vi_call += usize::from(vi == PointVi::Call);
                report.points_vi_unknown += usize::from(matches!(vi, PointVi::Unknown(_)));
            }
        }
    }
}

/// FIX-1021 A3 (정민님 2026-10-21 "시나리오 세우고 주문 걸어두는거"): the opening auction of the
/// date whose first regular second is `row` — a single-price point one nanosecond before it at
/// the second's open (`OPENING_AUCTION`, `auction_price` = the open, no book, no print), so a
/// limit that rested from the pre-open fills at the open when the open is at or under it, its
/// whole remainder (the fill models' auction rule: `AUCTION_FILL`, `AUCTION_SIZE_UNKNOWN`), and
/// one above the open rests on into the session. An order sent in the session never meets it:
/// the walk starts at the order's submission. The open is the session's first print — KRX's
/// 09:00 call, the US opening cross — the bar the collector records it in.
///
/// # Errors
///
/// [`FeedError::Bar`] for an open that is no price, or a second at the first instant.
fn opening_auction(row: &BarRow, quality: Quality) -> Result<MarketSnapshot, FeedError> {
    let at_ns = row
        .ts_ns
        .checked_sub(1)
        .ok_or_else(|| FeedError::bar(row, "the auction instant leaves i64"))?;
    let open = Price::new(row.open, row.price_scale)
        .map_err(|error| FeedError::bar(row, format!("open: {error}")))?;
    let point = MarketPoint::new(
        at_ns,
        None,
        None,
        SessionPhase::OpeningAuction,
        Some(open),
        None,
        None,
    )
    .map_err(|error| FeedError::bar(row, error.to_string()))?;
    Ok(MarketSnapshot::new(point, quality))
}

/// Adds `tape`'s session-close marker once the session of its date is complete
/// at `now` and every earlier second is on the tape.
///
/// The close is resolved from the calendar once per date: a date the calendar
/// has no verdict for is reported once and gets no marker, because a marker is
/// a statement that the session ended and nothing says it did.
fn close_session(
    tape: &mut InstrumentTape,
    now_ns: i64,
    market: MarketId,
    adapter: &mut ShadowExecutionAdapter,
    calendar: &dyn MarketCalendar,
    report: &mut FeedAdvance,
) -> Result<(), FeedError> {
    let Some(date) = tape.date else {
        return Ok(());
    };
    let state = match tape.close {
        Some((resolved, state)) if resolved == date => state,
        _ => {
            let state = match session_close_ns(calendar, market, date) {
                Ok(Some(close_ns)) => SessionClose::At(close_ns),
                Ok(None) => SessionClose::NoSession,
                Err(error) => {
                    report.degraded.push(error.to_string());
                    SessionClose::NoSession
                }
            };
            tape.close = Some((date, state));
            state
        }
    };
    let SessionClose::At(close_ns) = state else {
        return Ok(());
    };
    if now_ns < close_ns
        || tape
            .pending
            .first_key_value()
            .is_some_and(|(ts, _)| *ts < close_ns)
    {
        return Ok(());
    }
    tape.close = Some((date, SessionClose::Marked));
    let marker = MarketPoint::new(close_ns, None, None, SessionPhase::Closed, None, None, None)
        .map_err(|error| FeedError::Contract(format!("session-close marker: {error}")))?;
    if tape.admit(
        adapter,
        MarketSnapshot::new(marker, Quality::Healthy),
        report,
    )? {
        report.markers += 1;
    }
    Ok(())
}

#[cfg(test)]
mod dated_session_tests {
    use super::*;

    #[test]
    fn close_marker_waits_for_the_dated_completion_and_unknown_is_refused() {
        use stock_data::calendar::{LocalMinute, SessionHours, TradingDaySet};
        let date = NaiveDate::from_ymd_opt(2026, 9, 21).unwrap();
        let mut hours = SessionHours::standard(MarketId::Kr, false);
        hours.close_auction = LocalMinute::new(16, 20).unwrap();
        hours.session_complete = LocalMinute::new(16, 30).unwrap();
        hours.after_hours = LocalMinute::new(16, 40).unwrap();
        let calendar = TradingDaySet::kr(
            BTreeSet::from([date]),
            (date, date.succ_opt().unwrap()),
            "fixture",
        )
        .unwrap()
        .with_session_hours(BTreeMap::from([(date, hours)]))
        .unwrap();
        let expected = chrono::DateTime::parse_from_rfc3339("2026-09-21T16:30:00+09:00")
            .unwrap()
            .timestamp_nanos_opt()
            .unwrap();
        assert_eq!(
            session_close_ns(&calendar, MarketId::Kr, date).unwrap(),
            Some(expected)
        );
        assert_eq!(
            session_close_ns(&calendar, MarketId::Kr, date.succ_opt().unwrap()).unwrap(),
            None
        );
        assert!(session_close_ns(&calendar, MarketId::Kr, date.pred_opt().unwrap()).is_err());
    }
}
