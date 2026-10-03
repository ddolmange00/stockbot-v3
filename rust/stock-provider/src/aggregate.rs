//! Tick -> bar aggregation for the 1s and 1m live roll-up
//! (`plan/impl/IMP-50-DATA.md` §8·§9, `plan/S8.md` §B IN-0055).
//!
//! # Bar contract
//!
//! * A bar is labelled by its **interval start** and closes over `[start, end)`.
//! * Bar identity is `(instrument, market, tf, interval_start, revision)`.
//! * "No trade" and "no feed" are different facts and are represented by
//!   different field sets, not by the same zeroed row:
//!   [`BarStatus::NoTrade`] carries `volume = 0` and no prices,
//!   [`BarStatus::Missing`] carries nothing at all. A `MISSING` bar with
//!   `volume = 0` would read as a quiet market.
//! * A bar that traded **and** overlapped a feed outage is still `TRADED`, but
//!   carries [`LiveBar::coverage_gap`]: its OHLCV is what we saw, not what the
//!   market did. Partial observation must not masquerade as complete.
//! * A tick that arrives after its bar closed revises that bar
//!   ([`BarEvent::Revised`], `revision + 1`) while it is inside the grace
//!   window, and is reported as [`BarEvent::LateBeyondGrace`] afterwards. Past
//!   bars are never silently rewritten outside the window.
//! * Determinism: the same tick order and the same `now_ns` sequence produce
//!   the same event sequence, so live aggregation and replay agree.
//!
//! # Two clocks, and why liveness uses the market one
//!
//! Every entry point takes an **ingest** instant (`now_ns`, when we received
//! something) and works on **event** instants (`occurred_at_ns`, when the
//! market did something). Liveness — the NO_TRADE/MISSING decision — is judged
//! purely in event time: if a batch of five delayed frames lands at once, the
//! ingest clock jumps but the market was still silent, and counting the ingest
//! jump as "the feed was alive" would forge NO_TRADE bars over a real outage.
//! The ingest clock is used only for the grace window and for refusing a
//! genuinely backwards receiver clock; it is **not** a close watermark, so a
//! late frame is late, not an error.
//!
//! # The session policy is `stock-data`'s, not ours
//!
//! Which session states may enter a bar is
//! [`stock_data::resample::SessionPolicy`], read against
//! [`stock_data::resample::SessionContext`], and an instant is classified with
//! [`stock_data::resample::SessionContext::state_at`]. Nothing here re-decides
//! what a trading session is — that is the S8 B pure kernel's judgement, and a
//! second implementation is exactly the live/replay drift IN-0055 forbids. A
//! print the policy refuses is reported as [`BarEvent::OutsideSession`] and
//! never enters a bar; an interval the policy refuses emits no bar at all and
//! is counted in [`TickAggregator::excluded_by_policy`], mirroring
//! [`stock_data::resample::Resampled::excluded_by_policy`].
//!
//! Only `S1` and `M1` are aggregated here. Every higher timeframe has one
//! source of truth — `stock-data::resample` — and is never produced twice.

use std::collections::BTreeMap;

use stock_data::calendar::session::{SessionState, local_minute, market_tz};
use stock_data::resample::{SessionContext, SessionPolicy};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;

use crate::error::ProviderError;
use crate::kis::frame::KisTradeFrame;

mod checkpoint;
pub use checkpoint::AggregationCheckpoint;
mod live_bar_wire;

const NS_PER_SEC: i64 = 1_000_000_000;

/// One executed trade, venue-neutral.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trade {
    instrument_id: InstrumentId,
    market: MarketId,
    price: Fixed,
    size: Fixed,
    occurred_at_ns: i64,
}

impl Trade {
    /// Builds a trade, refusing a non-positive price or size: a zero-size
    /// print is not a trade, and admitting it would let a bar claim volume it
    /// never had.
    pub fn new(
        instrument_id: InstrumentId,
        market: MarketId,
        price: Fixed,
        size: Fixed,
        occurred_at_ns: i64,
    ) -> Result<Trade, ProviderError> {
        if price.raw() <= 0 {
            return Err(ProviderError::NonPositive {
                what: "trade price",
                value: price.raw(),
            });
        }
        if size.raw() <= 0 {
            return Err(ProviderError::NonPositive {
                what: "trade size",
                value: size.raw(),
            });
        }
        Ok(Trade {
            instrument_id,
            market,
            price,
            size,
            occurred_at_ns,
        })
    }

    /// Instrument the print belongs to.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Market the print belongs to.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Executed price.
    pub const fn price(&self) -> Fixed {
        self.price
    }

    /// Executed size.
    pub const fn size(&self) -> Fixed {
        self.size
    }

    /// Market event time.
    pub const fn occurred_at_ns(&self) -> i64 {
        self.occurred_at_ns
    }
}

impl TryFrom<&KisTradeFrame> for Trade {
    type Error = ProviderError;

    /// Lifts a decoded `H0STCNT0` record into the aggregator's input.
    fn try_from(frame: &KisTradeFrame) -> Result<Trade, ProviderError> {
        Trade::new(
            frame.instrument_id().clone(),
            frame.market(),
            frame.price(),
            frame.trade_volume(),
            frame.pit().occurred_at_ns(),
        )
    }
}

/// The session contract a live aggregator runs under.
///
/// A parameter record over the two `stock-data` types, so live aggregation and
/// `stock_data::resample` can be handed the **same values** and cannot drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionRules {
    /// Which session states may enter a bar.
    pub policy: SessionPolicy,
    /// Market and day verdict the policy is read against.
    pub session: SessionContext,
}

impl SessionRules {
    /// Session state at `ts_ns`, via `stock-data`'s own classifier.
    pub fn session_state_at_ns(&self, ts_ns: i64) -> SessionState {
        let tz = market_tz(self.session.market);
        self.session.state_at(local_minute(ts_ns, tz))
    }

    /// May a print (or a bar labelled) at `ts_ns` enter a bucket?
    pub fn admits_ns(&self, ts_ns: i64) -> bool {
        self.policy.admits(self.session_state_at_ns(ts_ns))
    }
}

provider_enum! {
    /// Why a bar looks the way it does.
    pub enum BarStatus {
        /// At least one print landed in the interval.
        Traded => "TRADED",
        /// The feed was confirmed alive across the interval and nothing traded.
        NoTrade => "NO_TRADE",
        /// The feed was not confirmed alive across the interval, so whether
        /// anything traded is unknown.
        Missing => "MISSING",
    }
}

/// A closed bar.
///
/// Fields are private and [`TickAggregator`] is the only producer, so the
/// field set always matches [`BarStatus`]: prices exist iff the bar traded,
/// volume exists iff the feed was observed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "live_bar_wire::LiveBarWire")]
pub struct LiveBar {
    instrument_id: InstrumentId,
    market: MarketId,
    tf: Timeframe,
    interval_start_ns: i64,
    interval_end_ns: i64,
    open: Option<Fixed>,
    high: Option<Fixed>,
    low: Option<Fixed>,
    close: Option<Fixed>,
    volume: Option<Fixed>,
    turnover: Option<Fixed>,
    revision: u32,
    status: BarStatus,
    coverage_gap: bool,
}

impl LiveBar {
    /// Instrument the bar belongs to.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Market the bar belongs to.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Bar timeframe.
    pub const fn tf(&self) -> Timeframe {
        self.tf
    }

    /// Label of the bar = inclusive interval start.
    pub const fn interval_start_ns(&self) -> i64 {
        self.interval_start_ns
    }

    /// Exclusive interval end.
    pub const fn interval_end_ns(&self) -> i64 {
        self.interval_end_ns
    }

    /// First traded price, `None` unless [`BarStatus::Traded`].
    pub const fn open(&self) -> Option<Fixed> {
        self.open
    }

    /// Highest traded price, `None` unless [`BarStatus::Traded`].
    pub const fn high(&self) -> Option<Fixed> {
        self.high
    }

    /// Lowest traded price, `None` unless [`BarStatus::Traded`].
    pub const fn low(&self) -> Option<Fixed> {
        self.low
    }

    /// Last traded price, `None` unless [`BarStatus::Traded`].
    pub const fn close(&self) -> Option<Fixed> {
        self.close
    }

    /// Traded size. `Some(0)` for [`BarStatus::NoTrade`], `None` for
    /// [`BarStatus::Missing`] — an unobserved interval has unknown volume, not
    /// zero volume.
    pub const fn volume(&self) -> Option<Fixed> {
        self.volume
    }

    /// Traded value (sum of `price * size`), quoted at the **price** scale of
    /// this instrument's prints — `0` for KRX won, `ZDIV` for the overseas
    /// feed. It is deliberately not the volume scale: the two are different
    /// units. Absence follows the same rules as [`LiveBar::volume`].
    pub const fn turnover(&self) -> Option<Fixed> {
        self.turnover
    }

    /// Revision; `0` on first close, incremented by each in-grace correction.
    pub const fn revision(&self) -> u32 {
        self.revision
    }

    /// Why the bar looks the way it does.
    pub const fn status(&self) -> BarStatus {
        self.status
    }

    /// Whether a confirmed feed outage overlapped this interval.
    ///
    /// Orthogonal to [`LiveBar::status`]: a `TRADED` bar with
    /// `coverage_gap == true` holds the prints we saw, and the market may have
    /// printed more. Anything that compares volumes or counts bars must read
    /// this before treating the bar as complete.
    pub const fn coverage_gap(&self) -> bool {
        self.coverage_gap
    }
}

/// What the aggregator emitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarEvent {
    /// A bar closed for the first time.
    Finalized(Box<LiveBar>),
    /// A closed bar was corrected by a late tick inside the grace window.
    Revised(Box<LiveBar>),
    /// A print landed in a session state the policy does not admit. It is
    /// **not** in any bar; the caller decides whether the auction/after-hours
    /// tape matters to it.
    OutsideSession {
        /// Instrument the print belongs to.
        instrument_id: InstrumentId,
        /// Timeframe this aggregator produces.
        tf: Timeframe,
        /// Event time of the refused print.
        occurred_at_ns: i64,
        /// Session state `stock-data` classified that instant as.
        state: SessionState,
        /// Instant the print reached the aggregator.
        arrived_at_ns: i64,
    },
    /// A tick arrived for a bar whose grace window had already expired. The
    /// bar is **not** rewritten; the caller decides whether to open a new data
    /// generation (`plan/impl/IMP-50-DATA.md` §9).
    LateBeyondGrace {
        /// Instrument the tick belongs to.
        instrument_id: InstrumentId,
        /// Timeframe of the bar it would have belonged to.
        tf: Timeframe,
        /// Label of the bar it would have belonged to.
        interval_start_ns: i64,
        /// Event time carried by the tick.
        trade_occurred_at_ns: i64,
        /// Instant the tick reached the aggregator.
        arrived_at_ns: i64,
    },
}

/// Mutable accumulator for one interval.
#[derive(Clone, Debug)]
struct Accumulator {
    open: Fixed,
    high: Fixed,
    low: Fixed,
    close: Fixed,
    volume: Fixed,
    turnover: Fixed,
    first_ts_ns: i64,
    last_ts_ns: i64,
}

impl Accumulator {
    fn start(trade: &Trade) -> Result<Accumulator, ProviderError> {
        Ok(Accumulator {
            open: trade.price,
            high: trade.price,
            low: trade.price,
            close: trade.price,
            volume: trade.size,
            turnover: turnover_of(trade)?,
            first_ts_ns: trade.occurred_at_ns,
            last_ts_ns: trade.occurred_at_ns,
        })
    }

    /// Merges a print. Out-of-order prints inside the same interval are placed
    /// by their event time, so `open`/`close` do not depend on arrival order.
    fn merge(&mut self, trade: &Trade) -> Result<(), ProviderError> {
        if trade.price.scale() != self.open.scale() {
            return Err(ProviderError::InconsistentScale {
                what: "bar price",
                left: self.open.scale(),
                right: trade.price.scale(),
            });
        }
        if trade.price.raw() > self.high.raw() {
            self.high = trade.price;
        }
        if trade.price.raw() < self.low.raw() {
            self.low = trade.price;
        }
        if trade.occurred_at_ns < self.first_ts_ns {
            self.first_ts_ns = trade.occurred_at_ns;
            self.open = trade.price;
        }
        if trade.occurred_at_ns >= self.last_ts_ns {
            self.last_ts_ns = trade.occurred_at_ns;
            self.close = trade.price;
        }
        self.volume = add(self.volume, trade.size, "bar volume")?;
        self.turnover = add(self.turnover, turnover_of(trade)?, "bar turnover")?;
        Ok(())
    }
}

/// A bar that has already closed, kept only while it can still be revised.
#[derive(Clone, Debug)]
struct ClosedBar {
    accumulator: Option<Accumulator>,
    observed: bool,
    coverage_gap: bool,
    revision: u32,
    finalized_at_ns: i64,
}

/// Deterministic per-instrument tick aggregator.
///
/// One aggregator serves one instrument: the instrument is bound by the first
/// print and a print for any other instrument is refused **before** any clock
/// moves, so a mis-routed frame cannot silently extend liveness.
#[derive(Clone, Debug)]
pub struct TickAggregator {
    tf: Timeframe,
    interval_ns: i64,
    late_grace_ns: i64,
    /// Longest silence in **event time** that still counts as a live feed.
    /// Set it to the heartbeat period the transport promises.
    feed_sla_ns: i64,
    /// Scale used for a `NO_TRADE` zero before anything has been observed.
    price_scale: u8,
    /// Session contract, shared verbatim with `stock_data::resample`.
    rules: SessionRules,
    /// Instant the caller declared coverage to start at, if any.
    session_start_ns: Option<i64>,
    /// Prints and intervals the session policy refused.
    excluded_by_policy: u64,
    /// Price scale of the most recent observed print, if any.
    observed_price_scale: Option<u8>,
    /// Size scale of the most recent observed print, if any.
    observed_size_scale: Option<u8>,
    instrument: Option<(InstrumentId, MarketId)>,
    current_start_ns: Option<i64>,
    current: Option<Accumulator>,
    /// Closed bars still inside their grace window, keyed by interval start.
    closed: BTreeMap<i64, ClosedBar>,
    /// Latest **event** instant the feed was confirmed alive at.
    last_event_ns: Option<i64>,
    /// Confirmed feed outages as half-open `(from, to)` **event** instants.
    outages: Vec<(i64, i64)>,
    /// Highest ingest instant this aggregator has seen.
    ingest_watermark_ns: Option<i64>,
    /// Start of the next interval that may still be closed (event time).
    next_close_start_ns: Option<i64>,
}

impl TickAggregator {
    /// Builds an aggregator for `S1` or `M1`.
    ///
    /// * `late_grace_ns` is measured from the instant a bar was finalized, not
    ///   from the interval end: the window exists to absorb delivery lag, and
    ///   delivery lag is counted from when we decided the bar was done.
    /// * `feed_sla_ns` is the longest silence in event time that still counts
    ///   as a live feed — the heartbeat period. A larger gap is an outage.
    /// * `price_scale` is the venue scale used for a `NO_TRADE` zero before
    ///   any print has been observed (KRX won = 0).
    /// * `rules` are the **same** `stock-data` session values a replay
    ///   `ResampleSpec` would carry, so the two paths cannot disagree about
    ///   what is in session.
    pub fn new(
        tf: Timeframe,
        late_grace_ns: i64,
        feed_sla_ns: i64,
        price_scale: u8,
        rules: SessionRules,
    ) -> Result<TickAggregator, ProviderError> {
        rules
            .session
            .hours()
            .validate()
            .map_err(|error| ProviderError::InvalidSessionHours {
                reason: error.to_string(),
            })?;
        let interval_ns = match tf {
            Timeframe::S1 => NS_PER_SEC,
            Timeframe::M1 => 60 * NS_PER_SEC,
            other => return Err(ProviderError::UnsupportedTimeframe(other.code())),
        };
        if late_grace_ns < 0 {
            return Err(ProviderError::NegativeWindow {
                what: "late_grace_ns",
                value: late_grace_ns,
            });
        }
        if feed_sla_ns <= 0 {
            return Err(ProviderError::NegativeWindow {
                what: "feed_sla_ns must be at least 1",
                value: feed_sla_ns,
            });
        }
        // Proves the scale is inside the `Fixed` contract now rather than at
        // the first NO_TRADE bar.
        Fixed::new(0, price_scale)?;
        Ok(TickAggregator {
            tf,
            interval_ns,
            late_grace_ns,
            feed_sla_ns,
            price_scale,
            rules,
            session_start_ns: None,
            excluded_by_policy: 0,
            observed_price_scale: None,
            observed_size_scale: None,
            instrument: None,
            current_start_ns: None,
            current: None,
            closed: BTreeMap::new(),
            last_event_ns: None,
            outages: Vec::new(),
            ingest_watermark_ns: None,
            next_close_start_ns: None,
        })
    }

    /// Initial price unit of this instrument's stream, including empty bars.
    pub const fn price_scale(&self) -> u8 {
        self.price_scale
    }

    /// Timeframe this aggregator produces.
    pub const fn tf(&self) -> Timeframe {
        self.tf
    }

    /// Interval length in nanoseconds.
    pub const fn interval_ns(&self) -> i64 {
        self.interval_ns
    }

    /// The session contract in force.
    pub const fn rules(&self) -> SessionRules {
        self.rules
    }

    /// How many prints and intervals the session policy has refused.
    ///
    /// The live counterpart of
    /// [`stock_data::resample::Resampled::excluded_by_policy`]: positive means
    /// the policy cut tape, not that the feed was thin.
    pub const fn excluded_by_policy(&self) -> u64 {
        self.excluded_by_policy
    }

    /// Opens the session frame at `session_start_ns`.
    ///
    /// Without it the aggregator emits nothing until the first print, so a
    /// session that never traded would produce no bars at all instead of a run
    /// of `NO_TRADE`/`MISSING`. Binding the instrument is still the first
    /// print's job, so the session frame alone emits nothing.
    pub fn start_session(
        &mut self,
        instrument_id: InstrumentId,
        market: MarketId,
        session_start_ns: i64,
    ) -> Result<(), ProviderError> {
        if let Some(existing) = self.next_close_start_ns {
            return Err(ProviderError::SessionAlreadyOpen {
                interval_start_ns: existing,
            });
        }
        if market != self.rules.session.market {
            return Err(ProviderError::InstrumentMismatch {
                bound: self.rules.session.market.code().to_string(),
                received: market.code().to_string(),
            });
        }
        self.bind(instrument_id, market)?;
        self.next_close_start_ns = Some(self.bucket_of(session_start_ns)?);
        self.session_start_ns = Some(session_start_ns);
        Ok(())
    }

    /// Records that the feed was alive **as of the market instant**
    /// `event_ns`, received at `now_ns`.
    ///
    /// Empty intervals are only [`BarStatus::NoTrade`] when liveness was
    /// confirmed across them in event time; without that they are
    /// [`BarStatus::Missing`].
    pub fn heartbeat(&mut self, event_ns: i64, now_ns: i64) -> Result<(), ProviderError> {
        self.observe(event_ns, now_ns)
    }

    /// Feeds one print and returns everything that closed or was corrected.
    pub fn push(&mut self, trade: &Trade, now_ns: i64) -> Result<Vec<BarEvent>, ProviderError> {
        // Validate first: a rejected frame must not move any clock (finding
        // S2-④). `bind` is checked before `observe` for exactly that reason.
        self.bind(trade.instrument_id.clone(), trade.market)?;
        let bucket = self.bucket_of(trade.occurred_at_ns)?;
        let state = self.rules.session_state_at_ns(trade.occurred_at_ns);
        // An out-of-session frame still proves the transport is alive, so it
        // advances liveness — it just never enters a bar.
        self.observe(trade.occurred_at_ns, now_ns)?;

        if !self.rules.policy.admits(state) {
            self.excluded_by_policy = self.excluded_by_policy.saturating_add(1);
            return Ok(vec![BarEvent::OutsideSession {
                instrument_id: trade.instrument_id.clone(),
                tf: self.tf,
                occurred_at_ns: trade.occurred_at_ns,
                state,
                arrived_at_ns: now_ns,
            }]);
        }
        self.observed_price_scale = Some(trade.price.scale());
        self.observed_size_scale = Some(trade.size.scale());

        let mut events = Vec::new();

        // Anything below the close watermark belongs to a bar that already
        // shipped, whether or not a bar is currently open. This is an ordinary
        // late arrival, never a clock error.
        if self
            .next_close_start_ns
            .is_some_and(|next_close| bucket < next_close)
        {
            events.push(self.apply_late(trade, bucket, now_ns)?);
            return Ok(events);
        }

        if self.current_start_ns == Some(bucket) {
            self.merge_current(trade)?;
            return Ok(events);
        }

        // `bucket` is at or after the close watermark and is not the open bar,
        // so everything up to it can close and a fresh bar opens.
        events.extend(self.close_through(bucket, now_ns)?);
        self.next_close_start_ns = Some(bucket);
        self.current_start_ns = Some(bucket);
        self.current = Some(Accumulator::start(trade)?);
        Ok(events)
    }

    /// Closes every interval that ends at or before the **event** instant
    /// `ts_ns`.
    ///
    /// `ts_ns` is market time and does not touch the ingest clock, so calling
    /// this never turns a subsequently delivered late frame into an error.
    pub fn close_until(&mut self, ts_ns: i64) -> Result<Vec<BarEvent>, ProviderError> {
        if self.next_close_start_ns.is_none() {
            // No session frame and no print: there is nothing to emit bars
            // against, and inventing one would fabricate history.
            return Ok(Vec::new());
        }
        // `floor(ts / interval) * interval` is the first interval start whose
        // bar is not yet complete at `ts_ns`: its end is `start + interval`,
        // which is strictly greater than `ts_ns`, while the previous interval
        // ends at or before it.
        let stop_exclusive = floor_div(ts_ns, self.interval_ns)
            .checked_mul(self.interval_ns)
            .ok_or(ProviderError::Overflow("close_until"))?;
        let events = self.close_through(stop_exclusive, self.close_ingest_instant())?;
        self.prune_outages();
        Ok(events)
    }

    /// Bars still inside their grace window, oldest first.
    pub fn revisable_intervals(&self) -> Vec<i64> {
        self.closed.keys().copied().collect()
    }

    /// Latest market instant the feed was confirmed alive at.
    pub const fn last_event_ns(&self) -> Option<i64> {
        self.last_event_ns
    }

    // --- internals ---------------------------------------------------------

    /// Ingest instant to stamp on bars closed by `close_until`.
    ///
    /// `close_until` carries market time only, so the grace window is measured
    /// from the last ingest instant actually observed; before anything has
    /// arrived there is nothing to be late against and `0` is as good as any.
    fn close_ingest_instant(&self) -> i64 {
        self.ingest_watermark_ns.unwrap_or(0)
    }

    /// Records a feed signal: `event_ns` in market time, `now_ns` in ingest
    /// time.
    fn observe(&mut self, event_ns: i64, now_ns: i64) -> Result<(), ProviderError> {
        if let Some(watermark) = self.ingest_watermark_ns
            && now_ns < watermark
        {
            return Err(ProviderError::ClockWentBackward {
                now_ns,
                previous_ns: watermark,
            });
        }
        self.ingest_watermark_ns = Some(now_ns);

        match self.last_event_ns {
            None => {
                // Coverage is not retroactive: nothing was observed between the
                // declared start of the session (or, absent one, the start of
                // the first bar) and the first signal, so that span is an
                // outage rather than a quietly live market.
                let anchor = match self.session_start_ns {
                    Some(start) => Some(start),
                    None => self.bucket_of(event_ns).ok(),
                };
                if let Some(anchor) = anchor
                    && anchor < event_ns
                {
                    self.outages.push((anchor, event_ns));
                }
                self.last_event_ns = Some(event_ns);
            }
            Some(previous) if event_ns > previous => {
                let gap = event_ns
                    .checked_sub(previous)
                    .ok_or(ProviderError::Overflow("feed gap"))?;
                if gap > self.feed_sla_ns {
                    self.outages.push((previous, event_ns));
                }
                self.last_event_ns = Some(event_ns);
            }
            // An out-of-order (older) event proves nothing new about liveness
            // and must not move it backwards.
            Some(_) => {}
        }

        // Prune on every feed signal, not only when a bar closes: a stream
        // that goes quiet must not keep expired bars alive in the revision
        // map. A pruned bar is by definition past its grace window, so
        // dropping it cannot turn a `Revised` into a `LateBeyondGrace`.
        self.prune_closed(now_ns);
        Ok(())
    }

    fn bind(&mut self, instrument_id: InstrumentId, market: MarketId) -> Result<(), ProviderError> {
        if market != self.rules.session.market {
            return Err(ProviderError::InstrumentMismatch {
                bound: self.rules.session.market.code().to_string(),
                received: market.code().to_string(),
            });
        }
        match &self.instrument {
            None => {
                self.instrument = Some((instrument_id, market));
                Ok(())
            }
            Some((bound, _)) if bound == &instrument_id => Ok(()),
            Some((bound, _)) => Err(ProviderError::InstrumentMismatch {
                bound: bound.to_string(),
                received: instrument_id.to_string(),
            }),
        }
    }

    fn merge_current(&mut self, trade: &Trade) -> Result<(), ProviderError> {
        // `current_start_ns == Some(bucket)` is the only caller, and the two
        // fields are written together, so a missing accumulator here is a
        // broken invariant rather than an empty bar to start.
        let accumulator = self
            .current
            .as_mut()
            .ok_or_else(|| ProviderError::InconsistentBar {
                status: "TRADED",
                reason: "an interval is open with no accumulator".to_string(),
            })?;
        accumulator.merge(trade)
    }

    fn bucket_of(&self, ts_ns: i64) -> Result<i64, ProviderError> {
        floor_div(ts_ns, self.interval_ns)
            .checked_mul(self.interval_ns)
            .ok_or(ProviderError::Overflow("TickAggregator::bucket_of"))
    }

    /// Closes every interval whose start is `< stop_exclusive`.
    fn close_through(
        &mut self,
        stop_exclusive: i64,
        now_ns: i64,
    ) -> Result<Vec<BarEvent>, ProviderError> {
        let Some(mut start) = self.next_close_start_ns else {
            return Ok(Vec::new());
        };
        let mut events = Vec::new();
        while start < stop_exclusive {
            let end = start
                .checked_add(self.interval_ns)
                .ok_or(ProviderError::Overflow("close_through"))?;
            // The bar is labelled by its interval start, so the policy is read
            // at exactly the instant `resample` would read it for the same bar.
            if !self.rules.admits_ns(start) {
                self.excluded_by_policy = self.excluded_by_policy.saturating_add(1);
                if self.current_start_ns == Some(start) {
                    self.current_start_ns = None;
                    self.current = None;
                }
                start = end;
                continue;
            }
            let accumulator = if self.current_start_ns == Some(start) {
                self.current_start_ns = None;
                self.current.take()
            } else {
                None
            };
            let observed = accumulator.is_some() || self.interval_observed(start, end);
            let coverage_gap = self.interval_has_outage(start, end);
            let bar = self.build_bar(start, end, accumulator.clone(), observed, coverage_gap, 0)?;
            self.closed.insert(
                start,
                ClosedBar {
                    accumulator,
                    observed,
                    coverage_gap,
                    revision: 0,
                    finalized_at_ns: now_ns,
                },
            );
            events.push(BarEvent::Finalized(Box::new(bar)));
            start = end;
        }
        self.next_close_start_ns = Some(start);
        self.prune_closed(now_ns);
        self.prune_outages();
        Ok(events)
    }

    /// Was the feed confirmed alive across the whole of `[start, end)`?
    fn interval_observed(&self, start: i64, end: i64) -> bool {
        self.last_event_ns.is_some_and(|last| last >= end) && !self.interval_has_outage(start, end)
    }

    /// Did a confirmed outage overlap `[start, end)`?
    fn interval_has_outage(&self, start: i64, end: i64) -> bool {
        self.outages
            .iter()
            .any(|(from, to)| *from < end && *to > start)
    }

    fn apply_late(
        &mut self,
        trade: &Trade,
        bucket: i64,
        now_ns: i64,
    ) -> Result<BarEvent, ProviderError> {
        let in_grace = self.closed.get(&bucket).is_some_and(|closed| {
            now_ns.saturating_sub(closed.finalized_at_ns) <= self.late_grace_ns
        });
        if !in_grace {
            return Ok(BarEvent::LateBeyondGrace {
                instrument_id: trade.instrument_id.clone(),
                tf: self.tf,
                interval_start_ns: bucket,
                trade_occurred_at_ns: trade.occurred_at_ns,
                arrived_at_ns: now_ns,
            });
        }

        let end = bucket
            .checked_add(self.interval_ns)
            .ok_or(ProviderError::Overflow("apply_late"))?;
        let (accumulator, coverage_gap, revision) = {
            let closed =
                self.closed
                    .get_mut(&bucket)
                    .ok_or_else(|| ProviderError::InconsistentBar {
                        status: "TRADED",
                        reason: format!("no retained bar for interval {bucket}"),
                    })?;
            match closed.accumulator.as_mut() {
                Some(accumulator) => accumulator.merge(trade)?,
                None => closed.accumulator = Some(Accumulator::start(trade)?),
            }
            closed.observed = true;
            closed.revision = closed
                .revision
                .checked_add(1)
                .ok_or(ProviderError::Overflow("bar revision"))?;
            (
                closed.accumulator.clone(),
                closed.coverage_gap,
                closed.revision,
            )
        };
        let bar = self.build_bar(bucket, end, accumulator, true, coverage_gap, revision)?;
        Ok(BarEvent::Revised(Box::new(bar)))
    }

    fn build_bar(
        &self,
        start: i64,
        end: i64,
        accumulator: Option<Accumulator>,
        observed: bool,
        coverage_gap: bool,
        revision: u32,
    ) -> Result<LiveBar, ProviderError> {
        let (instrument_id, market) =
            self.instrument
                .clone()
                .ok_or_else(|| ProviderError::InconsistentBar {
                    status: "TRADED",
                    reason: "no instrument bound to this aggregator".to_string(),
                })?;
        // A NO_TRADE zero is quoted in the same scale as the prints around it,
        // so a consumer can add it to a traded bar without a rescale. Volume
        // and turnover are different units and carry their own scales: before
        // the first print, sizes default to integer counts and prices to the
        // venue scale the constructor was given.
        let zero_volume = Fixed::new(0, self.observed_size_scale.unwrap_or(0))?;
        let zero_turnover = Fixed::new(0, self.observed_price_scale.unwrap_or(self.price_scale))?;
        let (status, open, high, low, close, volume, turnover) = match (accumulator, observed) {
            (Some(a), _) => (
                BarStatus::Traded,
                Some(a.open),
                Some(a.high),
                Some(a.low),
                Some(a.close),
                Some(a.volume),
                Some(a.turnover),
            ),
            (None, true) => (
                BarStatus::NoTrade,
                None,
                None,
                None,
                None,
                Some(zero_volume),
                Some(zero_turnover),
            ),
            (None, false) => (BarStatus::Missing, None, None, None, None, None, None),
        };
        Ok(LiveBar {
            instrument_id,
            market,
            tf: self.tf,
            interval_start_ns: start,
            interval_end_ns: end,
            open,
            high,
            low,
            close,
            volume,
            turnover,
            revision,
            status,
            coverage_gap,
        })
    }

    /// Drops bars whose grace window expired, so memory is bounded by the
    /// window.
    fn prune_closed(&mut self, now_ns: i64) {
        let grace = self.late_grace_ns;
        self.closed
            .retain(|_, closed| now_ns.saturating_sub(closed.finalized_at_ns) <= grace);
    }

    /// Drops outages that can no longer affect a closable interval.
    fn prune_outages(&mut self) {
        if let Some(boundary) = self.next_close_start_ns {
            self.outages.retain(|(_, to)| *to > boundary);
        }
    }
}

fn floor_div(value: i64, divisor: i64) -> i64 {
    value.div_euclid(divisor)
}

fn add(left: Fixed, right: Fixed, what: &'static str) -> Result<Fixed, ProviderError> {
    if left.scale() != right.scale() {
        return Err(ProviderError::InconsistentScale {
            what,
            left: left.scale(),
            right: right.scale(),
        });
    }
    let raw = left
        .raw()
        .checked_add(right.raw())
        .ok_or(ProviderError::Overflow("bar accumulation"))?;
    Ok(Fixed::new(raw, left.scale())?)
}

/// `price * size`, expressed at the **price** scale.
///
/// Price and size are different units, so their scales are unrelated: KRX
/// quotes whole won against integer shares (`0 x 0`), the overseas feed quotes
/// its own `ZDIV` decimals against integer shares (`2 x 0`, `4 x 0`). A
/// difference between them is not a fault — refusing it is what used to stop
/// the first overseas print from ever building a bar.
///
/// The product naturally lives at `price_scale + size_scale`; it is then
/// expressed at `price_scale`, which is exact whenever the size is an integer
/// count. A fractional size that would drop digits is
/// [`stock_domain::error::DomainError::LossyRescale`] rather than a quietly
/// rounded turnover.
fn turnover_of(trade: &Trade) -> Result<Fixed, ProviderError> {
    let raw = trade
        .price
        .raw()
        .checked_mul(trade.size.raw())
        .ok_or(ProviderError::Overflow("turnover"))?;
    let product_scale = trade
        .price
        .scale()
        .checked_add(trade.size.scale())
        .ok_or(ProviderError::Overflow("turnover scale"))?;
    let product = Fixed::new(raw, product_scale)?;
    Ok(product.normalize_to(trade.price.scale())?)
}
