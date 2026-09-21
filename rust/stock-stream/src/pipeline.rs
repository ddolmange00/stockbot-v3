//! Frames in, 1-second bars and a live book out.
//!
//! ```text
//!  SessionEvent::Frame
//!        │
//!        ▼
//!  kis::frame::parse_frame ──┬─ Trade  ─▶ dedup ─▶ TickAggregator ─▶ BarEvent
//!        │                   │                                        │
//!        │                   └─ Quote  ─▶ quote::normalize ─▶ latest book
//!        │
//!        └─ control JSON (subscribe ACK) ─▶ counted, never parsed as market data
//!
//!  BarEvent::{Finalized,Revised} ─▶ batch ─▶ stock_lake::commit_partition
//! ```
//!
//! # Nothing here is re-implemented
//!
//! The parser, the book normalizer and the aggregator are
//! [`stock_provider`]'s; de-duplication and sequence state are
//! [`stock_feed`]'s; the atomic Parquet generation is [`stock_lake`]'s. This
//! module is the wiring plus three decisions those kernels leave to a caller:
//! which instant is "now", which bars are honest enough to persist, and which
//! partition a bar belongs in.
//!
//! # The clock is an argument
//!
//! Every entry point takes `now_ns`. The pipeline never reads a clock, so a
//! replay of the same frames with the same instants produces the same bars and
//! the same manifests.
//!
//! # Which bars are written
//!
//! Only [`BarStatus::Traded`] bars reach Parquet. `bars.v1` declares
//! open/high/low/close **non-nullable**, and a `NO_TRADE` or `MISSING` second
//! has no prices: writing `0` there is exactly the "missing degraded to zero"
//! that `stock_domain::quality` exists to prevent. The two are counted
//! ([`PipelineCounters::bars_no_trade`], [`PipelineCounters::bars_missing`]) and
//! logged, so an empty partition is distinguishable from a lost feed.
//!
//! On this feed the empty seconds are [`BarStatus::Missing`], not
//! [`BarStatus::NoTrade`]: `NO_TRADE` requires liveness confirmed in **event**
//! time across the whole second, and a KIS realtime stream sends nothing at all
//! between prints — its `PINGPONG` keepalive is a transport frame carrying no
//! market timestamp. Calling a silent second "empty" would assert an
//! observation nobody made.
//!
//! # NXT is observed, not merged
//!
//! `H0NXCNT0` prints are a second venue's tape for the same instrument. The
//! `bars` schema has no venue column, so merging them into the KRX bar would
//! assert a consolidated tape that nobody has specified, and writing them as a
//! second row would collide on the commit key
//! `(instrument_id, ts_ns, revision)`. They are therefore counted
//! ([`PipelineCounters::nxt_prints_unaggregated`]) and used for nothing else.
//! Consolidation is an open contract question, not a default.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use stock_data::resample::{SessionContext, SessionPolicy};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::instrument::InstrumentId;
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed};
use stock_domain::quality::Quality;
use stock_feed::dedup::{DedupStore, EventRef, Verdict};
use stock_feed::sequence::{SeqState, SeqTracker};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::schema::BARS_V1;
use stock_provider::aggregate::{
    BarEvent, BarStatus, LiveBar, SessionRules, TickAggregator, Trade,
};
use stock_provider::kis::frame::{KisRecord, SessionClock, TRADE_TR_ID, VENUE_KRX, parse_frame};
use stock_provider::quote::{CanonicalQuote, Venue, normalize};

use crate::config::SessionSpec;
use crate::error::StreamError;

/// Dataset the 1-second bars are committed to.
pub const BARS_DATASET: &str = "bars";
/// Commit key: the bar identity of `IMP-50-DATA.md` §8 that lives in the row.
pub const BARS_COMMIT_KEY: [&str; 3] = ["instrument_id", "ts_ns", "revision"];
/// `source_id` column value for everything this crate writes.
pub const SOURCE_ID: &str = "kis-ws";
/// Provider id used as the de-duplication source.
pub const DEDUP_SOURCE: &str = "kis_ws";
/// Default de-duplication TTL: long enough to catch a retransmit burst, short
/// enough that a trading day does not accumulate a slot per tick forever.
pub const DEFAULT_DEDUP_TTL_NS: i64 = 60 * 1_000_000_000;
/// Default grace for a late tick to revise a closed second.
pub const DEFAULT_LATE_GRACE_NS: i64 = 2 * 1_000_000_000;
/// Default longest event-time silence that still counts as a live feed.
pub const DEFAULT_FEED_SLA_NS: i64 = 5 * 1_000_000_000;
/// Default book staleness tolerance.
pub const DEFAULT_QUOTE_SLA_NS: i64 = 2 * 1_000_000_000;
/// Default silence after which the sequence tracker reports `Stale`.
pub const DEFAULT_STALE_AFTER_NS: i64 = 10 * 1_000_000_000;
/// Default rows that trigger a commit.
pub const DEFAULT_BATCH_ROWS: usize = 512;
/// Default age of the oldest pending bar that triggers a commit.
pub const DEFAULT_BATCH_INTERVAL_NS: i64 = 5 * 1_000_000_000;

/// Everything the pipeline needs that is not a frame.
#[derive(Clone, Debug)]
pub struct PipelineConfig {
    /// Session the frames belong to; supplies the date and local midnight.
    pub session: SessionSpec,
    /// Session contract, handed verbatim to every aggregator.
    pub rules: SessionRules,
    /// Grace for a late tick to revise a closed bar.
    pub late_grace_ns: i64,
    /// Longest event-time silence that still counts as a live feed.
    pub feed_sla_ns: i64,
    /// Venue price scale for a bar with no observed print (KRX won = 0).
    pub price_scale: u8,
    /// Book staleness tolerance.
    pub quote_sla_ns: i64,
    /// Silence after which the sequence tracker reports `Stale`.
    pub stale_after_ns: i64,
    /// De-duplication TTL per frame class.
    pub dedup_ttl_ns: i64,
    /// Pending rows that trigger a commit.
    pub batch_rows: usize,
    /// Age of the oldest pending bar that triggers a commit.
    pub batch_interval_ns: i64,
    /// Hash buckets per intraday partition.
    pub bucket_count: u16,
}

impl PipelineConfig {
    /// Defaults for a KR session: continuous matching only, KRX won scale.
    ///
    /// `SessionPolicy::RegularOnly` is deliberate — an auction print carries no
    /// continuous-market liquidity and would distort a 1-second bar that
    /// execution reads. The aggregator reports refused prints through
    /// [`TickAggregator::excluded_by_policy`], so the exclusion is visible.
    pub fn kr(session: SessionSpec) -> PipelineConfig {
        let rules = SessionRules {
            policy: SessionPolicy::RegularOnly,
            session: SessionContext {
                market: session.market(),
                is_trading_day: session.is_trading_day(),
                early_close: session.early_close(),
            },
        };
        PipelineConfig {
            session,
            rules,
            late_grace_ns: DEFAULT_LATE_GRACE_NS,
            feed_sla_ns: DEFAULT_FEED_SLA_NS,
            price_scale: 0,
            quote_sla_ns: DEFAULT_QUOTE_SLA_NS,
            stale_after_ns: DEFAULT_STALE_AFTER_NS,
            dedup_ttl_ns: DEFAULT_DEDUP_TTL_NS,
            batch_rows: DEFAULT_BATCH_ROWS,
            batch_interval_ns: DEFAULT_BATCH_INTERVAL_NS,
            bucket_count: INTRADAY_DEFAULT_BUCKETS,
        }
    }
}

/// What the pipeline has seen. Every field is a fact, not an estimate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineCounters {
    /// Lines handed to [`Pipeline::on_frame`].
    pub frames: u64,
    /// Subscribe/unsubscribe acknowledgements (JSON, not market data).
    pub control_messages: u64,
    /// Lines the parser refused.
    pub parse_failures: u64,
    /// Records decoded.
    pub records: u64,
    /// Records the de-duplication store had already seen.
    pub duplicates: u64,
    /// Records whose identity clashed with different bytes.
    pub conflicts: u64,
    /// KRX prints pushed into an aggregator.
    pub trades: u64,
    /// NXT prints observed but not aggregated (see the module docs).
    pub nxt_prints_unaggregated: u64,
    /// Overseas prints observed but not aggregated (see the module docs).
    pub overseas_prints_unaggregated: u64,
    /// Book snapshots normalized.
    pub quotes: u64,
    /// Book snapshots the normalizer refused.
    pub quotes_rejected: u64,
    /// Traded seconds closed for the first time — the rows that get written.
    pub bars_finalized: u64,
    /// Traded seconds corrected inside the grace window (`revision + 1`).
    pub bars_revised: u64,
    /// Closed seconds with a confirmed live feed and no print.
    pub bars_no_trade: u64,
    /// Closed seconds whose coverage was not confirmed.
    pub bars_missing: u64,
    /// Prints the session policy refused.
    pub outside_session: u64,
    /// Ticks that arrived after their bar's grace window closed.
    pub late_beyond_grace: u64,
    /// Rows committed to the lake.
    pub rows_committed: u64,
    /// Generations committed.
    pub generations_committed: u64,
    /// Times `now_ns` went backwards and was clamped to the last instant.
    pub clock_regressions: u64,
}

/// Outcome of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameOutcome {
    /// Market data: how many records were decoded, accepted and how many bar
    /// events they produced.
    Data {
        /// Records in the frame.
        records: usize,
        /// Records that were not duplicates.
        accepted: usize,
        /// Bar events produced.
        bar_events: usize,
    },
    /// A subscribe/unsubscribe acknowledgement.
    Control {
        /// `rt_cd` as the server wrote it, when present.
        rt_cd: Option<String>,
    },
    /// The line was refused. `code` is a [`StreamError::code`] value.
    Rejected {
        /// Error code, safe to log and count.
        code: &'static str,
    },
}

/// Whether a closed bar is a first close or a correction.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum BarKind {
    Finalized,
    Revised,
}

/// A bar waiting to be committed, with the provenance the manifest needs.
#[derive(Clone, Debug)]
struct PendingBar {
    bar: LiveBar,
    available_at_ns: i64,
    tr_id: &'static str,
    frame_ordinal: u64,
}

/// One partition's worth of rows, ready for [`LakeWriter::commit`].
#[derive(Clone, Debug)]
pub struct CommitUnit {
    /// Partition relative to the dataset, e.g. `market=KR/tf=S1/date=…/bucket=07`.
    pub partition: String,
    /// Rows, sorted by `(instrument_id, ts_ns, revision)`.
    pub batch: RecordBatch,
    /// Upstream provenance, deterministic order.
    pub source_revisions: Vec<String>,
}

impl CommitUnit {
    /// Rows in the batch.
    pub fn rows(&self) -> usize {
        self.batch.num_rows()
    }
}

/// The frame pipeline.
#[derive(Debug)]
pub struct Pipeline {
    config: PipelineConfig,
    aggregators: BTreeMap<String, TickAggregator>,
    quotes: BTreeMap<String, CanonicalQuote>,
    dedup: DedupStore,
    sequence: SeqTracker,
    pending: Vec<PendingBar>,
    pending_since_ns: Option<i64>,
    frame_ordinal: u64,
    last_now_ns: Option<i64>,
    counters: PipelineCounters,
    krx_venue: Venue,
}

impl Pipeline {
    /// Builds a pipeline over a session.
    pub fn new(config: PipelineConfig) -> Result<Pipeline, StreamError> {
        let ttl_by_class = BTreeMap::from([
            (TRADE_TR_ID.to_string(), config.dedup_ttl_ns),
            (
                stock_provider::kis::frame::NXT_TRADE_TR_ID.to_string(),
                config.dedup_ttl_ns,
            ),
            (
                stock_provider::kis::frame::QUOTE_TR_ID.to_string(),
                config.dedup_ttl_ns,
            ),
            (
                stock_provider::kis::frame::OVERSEAS_TRADE_TR_ID.to_string(),
                config.dedup_ttl_ns,
            ),
        ]);
        let sequence = SeqTracker::new(
            config.stale_after_ns,
            stock_feed::sequence::MAX_BUFFERED_DELTAS,
        )?;
        Ok(Pipeline {
            dedup: DedupStore::new(ttl_by_class)?,
            sequence,
            aggregators: BTreeMap::new(),
            quotes: BTreeMap::new(),
            pending: Vec::new(),
            pending_since_ns: None,
            frame_ordinal: 0,
            last_now_ns: None,
            counters: PipelineCounters::default(),
            krx_venue: Venue::new(VENUE_KRX)?,
            config,
        })
    }

    /// Counters so far.
    pub const fn counters(&self) -> PipelineCounters {
        self.counters
    }

    /// Latest book for an instrument, if one has been published.
    pub fn latest_quote(&self, instrument_id: &InstrumentId) -> Option<&CanonicalQuote> {
        self.quotes.get(instrument_id.as_str())
    }

    /// Instruments with a live book, sorted.
    pub fn quoted_instruments(&self) -> Vec<&str> {
        self.quotes.keys().map(String::as_str).collect()
    }

    /// Feed sequence state. KIS realtime frames carry no sequence number, so
    /// this is [`SeqState::DegradedNoSequence`] while data flows and
    /// [`SeqState::Stale`] once the silence exceeds the tolerance — the gap
    /// detection that a sequenced feed would give is genuinely unavailable,
    /// and is reported as such rather than as health.
    pub fn sequence_state(&self) -> SeqState {
        self.sequence.state()
    }

    /// Bars waiting for a commit.
    pub fn pending_bars(&self) -> usize {
        self.pending.len()
    }

    /// Processes one line from the socket.
    pub fn on_frame(&mut self, line: &str, now_ns: i64) -> Result<FrameOutcome, StreamError> {
        let now_ns = self.monotonic(now_ns);
        self.counters.frames = self.counters.frames.saturating_add(1);
        self.frame_ordinal = self.frame_ordinal.saturating_add(1);

        if line.trim_start().starts_with('{') {
            // A subscribe acknowledgement. Only `rt_cd` is read: the body of an
            // encrypted-TR acknowledgement carries key material, and this crate
            // neither subscribes to those TRs nor logs a control body.
            self.counters.control_messages = self.counters.control_messages.saturating_add(1);
            let rt_cd = serde_json::from_str::<serde_json::Value>(line)
                .ok()
                .and_then(|value| {
                    value
                        .get("body")
                        .and_then(|body| body.get("rt_cd"))
                        .and_then(|code| code.as_str())
                        .map(str::to_string)
                });
            return Ok(FrameOutcome::Control { rt_cd });
        }

        let clock = match SessionClock::new(self.config.session.midnight_ns(), now_ns) {
            Ok(clock) => clock,
            Err(err) => {
                self.counters.parse_failures = self.counters.parse_failures.saturating_add(1);
                tracing::warn!(code = %StreamError::from(err).code(), "frame refused before parse");
                return Ok(FrameOutcome::Rejected { code: "PROVIDER" });
            }
        };

        let records = match parse_frame(line, clock) {
            Ok(records) => records,
            Err(err) => {
                self.counters.parse_failures = self.counters.parse_failures.saturating_add(1);
                let error = StreamError::from(err);
                tracing::warn!(code = error.code(), "kis frame refused");
                return Ok(FrameOutcome::Rejected { code: error.code() });
            }
        };

        let total = records.len();
        let mut accepted = 0_usize;
        let mut bar_events = 0_usize;
        for record in records {
            self.counters.records = self.counters.records.saturating_add(1);
            if !self.admit(&record, now_ns)? {
                continue;
            }
            accepted += 1;
            bar_events += self.route(record, now_ns)?;
        }

        Ok(FrameOutcome::Data {
            records: total,
            accepted,
            bar_events,
        })
    }

    /// Closes every open bar whose interval ends at or before `event_ns`.
    ///
    /// Not called on a timer: closing ahead of the tape would emit a
    /// `NO_TRADE`/`MISSING` second for every instrument every second. It is the
    /// end-of-run (or end-of-session) flush, so the last traded second of a
    /// session is written instead of being dropped with the process.
    pub fn close_bars_until(&mut self, event_ns: i64, now_ns: i64) -> Result<usize, StreamError> {
        let now_ns = self.monotonic(now_ns);
        let mut closed: Vec<BarEvent> = Vec::new();
        for aggregator in self.aggregators.values_mut() {
            closed.extend(aggregator.close_until(event_ns)?);
        }
        let produced = closed.len();
        // Every aggregator in this build is fed by the KRX trade feed; NXT and
        // overseas prints never reach one (see the module docs).
        self.absorb(closed, TRADE_TR_ID, now_ns);
        Ok(produced)
    }

    /// Advances the staleness clock on a quiet socket and expires dedup slots.
    pub fn on_idle(&mut self, now_ns: i64) -> Result<(), StreamError> {
        let now_ns = self.monotonic(now_ns);
        self.sequence.on_tick(now_ns)?;
        self.dedup.evict_expired(now_ns)?;
        Ok(())
    }

    /// Clamps a backwards clock and counts it.
    ///
    /// A wall clock that steps backwards is an environment fact, not a late
    /// event; the kernels refuse it outright, so the pipeline pins `now_ns` to
    /// the last instant and records that it happened rather than letting one
    /// NTP correction end the session.
    fn monotonic(&mut self, now_ns: i64) -> i64 {
        match self.last_now_ns {
            Some(previous) if now_ns < previous => {
                self.counters.clock_regressions = self.counters.clock_regressions.saturating_add(1);
                tracing::warn!(
                    now_ns,
                    previous_ns = previous,
                    "wall clock stepped backwards; pinned to the last instant"
                );
                previous
            }
            _ => {
                self.last_now_ns = Some(now_ns);
                now_ns
            }
        }
    }

    /// De-duplication plus the sequence tick. Returns `false` for a record that
    /// has already been processed.
    fn admit(&mut self, record: &KisRecord, now_ns: i64) -> Result<bool, StreamError> {
        // KIS realtime frames carry no sequence number, so every record takes
        // the `DegradedNoSequence` path and identity falls to the content
        // fingerprint below.
        self.sequence.on_delta(None, now_ns)?;

        let (tr_id, instrument_id, occurred_at_ns, canonical) = match record {
            KisRecord::Trade(frame) => (
                TRADE_TR_ID,
                frame.instrument_id().as_str(),
                frame.pit().occurred_at_ns(),
                frame.raw().join("^"),
            ),
            KisRecord::NxtTrade(frame) => (
                stock_provider::kis::frame::NXT_TRADE_TR_ID,
                frame.instrument_id().as_str(),
                frame.pit().occurred_at_ns(),
                frame.raw().join("^"),
            ),
            KisRecord::Quote(frame) => (
                stock_provider::kis::frame::QUOTE_TR_ID,
                frame.instrument_id().as_str(),
                frame.pit().occurred_at_ns(),
                frame.raw().join("^"),
            ),
            KisRecord::OverseasTrade(frame) => (
                stock_provider::kis::frame::OVERSEAS_TRADE_TR_ID,
                frame.instrument_id().as_str(),
                frame.pit().occurred_at_ns(),
                frame.raw().join("^"),
            ),
        };

        let key = stock_feed::dedup::DedupKey::from_event(&EventRef {
            source_id: DEDUP_SOURCE,
            source_event_id: None,
            revision: None,
            supersedes: None,
            semantic_kind: tr_id,
            instrument_id: Some(instrument_id),
            occurred_at_ns,
            payload_canonical: canonical.as_bytes(),
        })?;

        match self.dedup.check(&key, now_ns)? {
            Verdict::Accept | Verdict::Revision(_) => Ok(true),
            Verdict::Duplicate => {
                self.counters.duplicates = self.counters.duplicates.saturating_add(1);
                Ok(false)
            }
            Verdict::Conflict { .. } => {
                // Unreachable for a content fingerprint (the fingerprint *is*
                // the slot), but a conflict is evidence, not noise: count it
                // and let the record through rather than silently dropping it.
                self.counters.conflicts = self.counters.conflicts.saturating_add(1);
                Ok(true)
            }
        }
    }

    /// Sends one decoded record to its consumer. Returns the number of bar
    /// events produced.
    fn route(&mut self, record: KisRecord, now_ns: i64) -> Result<usize, StreamError> {
        match record {
            KisRecord::Trade(frame) => {
                self.counters.trades = self.counters.trades.saturating_add(1);
                let trade = Trade::try_from(frame.as_ref())?;
                self.push_trade(&trade, frame.price().scale(), TRADE_TR_ID, now_ns)
            }
            KisRecord::NxtTrade(_) => {
                self.counters.nxt_prints_unaggregated =
                    self.counters.nxt_prints_unaggregated.saturating_add(1);
                Ok(0)
            }
            KisRecord::OverseasTrade(_) => {
                // `TickAggregator` computes turnover as price x size and refuses
                // a scale mismatch; an overseas price carries `ZDIV` decimals
                // while the size is a plain count, so this slice observes the
                // print and does not invent a scale for it (owner: S8 E-3).
                self.counters.overseas_prints_unaggregated =
                    self.counters.overseas_prints_unaggregated.saturating_add(1);
                Ok(0)
            }
            KisRecord::Quote(frame) => {
                match normalize(
                    frame.as_ref(),
                    &self.krx_venue,
                    None,
                    0,
                    now_ns,
                    self.config.quote_sla_ns,
                ) {
                    Ok(quote) => {
                        self.counters.quotes = self.counters.quotes.saturating_add(1);
                        self.quotes
                            .insert(frame.instrument_id().as_str().to_string(), quote);
                    }
                    Err(err) => {
                        self.counters.quotes_rejected =
                            self.counters.quotes_rejected.saturating_add(1);
                        tracing::warn!(
                            code = StreamError::from(err).code(),
                            instrument = %frame.instrument_id(),
                            "book snapshot refused"
                        );
                    }
                }
                Ok(0)
            }
        }
    }

    fn push_trade(
        &mut self,
        trade: &Trade,
        price_scale: u8,
        tr_id: &'static str,
        now_ns: i64,
    ) -> Result<usize, StreamError> {
        let instrument = trade.instrument_id().as_str().to_string();
        if !self.aggregators.contains_key(&instrument) {
            let aggregator = TickAggregator::new(
                Timeframe::S1,
                self.config.late_grace_ns,
                self.config.feed_sla_ns,
                price_scale,
                self.config.rules,
            )?;
            self.aggregators.insert(instrument.clone(), aggregator);
        }
        let Some(aggregator) = self.aggregators.get_mut(&instrument) else {
            return Err(StreamError::BarRow {
                reason: format!("aggregator for {instrument} vanished between insert and use"),
            });
        };
        let events = aggregator.push(trade, now_ns)?;
        let produced = events.len();
        self.absorb(events, tr_id, now_ns);
        Ok(produced)
    }

    fn absorb(&mut self, events: Vec<BarEvent>, tr_id: &'static str, now_ns: i64) {
        for event in events {
            match event {
                BarEvent::Finalized(bar) => {
                    self.queue(*bar, BarKind::Finalized, tr_id, now_ns);
                }
                BarEvent::Revised(bar) => {
                    self.queue(*bar, BarKind::Revised, tr_id, now_ns);
                }
                BarEvent::OutsideSession { .. } => {
                    self.counters.outside_session = self.counters.outside_session.saturating_add(1);
                }
                BarEvent::LateBeyondGrace { .. } => {
                    self.counters.late_beyond_grace =
                        self.counters.late_beyond_grace.saturating_add(1);
                }
            }
        }
    }

    /// Counts a closed bar and queues it when it has prices to write.
    ///
    /// The counters split on *status*, not on the event: a `NO_TRADE` second is
    /// as real a close as a traded one, and folding the two into one number
    /// would make "the feed went quiet" look like "the market did not trade".
    fn queue(&mut self, bar: LiveBar, kind: BarKind, tr_id: &'static str, now_ns: i64) {
        match bar.status() {
            BarStatus::Traded => match kind {
                BarKind::Finalized => {
                    self.counters.bars_finalized = self.counters.bars_finalized.saturating_add(1);
                }
                BarKind::Revised => {
                    self.counters.bars_revised = self.counters.bars_revised.saturating_add(1);
                }
            },
            BarStatus::NoTrade => {
                self.counters.bars_no_trade = self.counters.bars_no_trade.saturating_add(1);
                return;
            }
            BarStatus::Missing => {
                self.counters.bars_missing = self.counters.bars_missing.saturating_add(1);
                return;
            }
        }
        if self.pending_since_ns.is_none() {
            self.pending_since_ns = Some(now_ns);
        }
        self.pending.push(PendingBar {
            bar,
            available_at_ns: now_ns,
            tr_id,
            frame_ordinal: self.frame_ordinal,
        });
    }

    /// Builds the commit units that are due, or an empty vector.
    ///
    /// Due means the pending set reached [`PipelineConfig::batch_rows`], or its
    /// oldest bar is older than [`PipelineConfig::batch_interval_ns`]. `force`
    /// flushes whatever is there, which is what a shutdown does.
    pub fn take_ready(&mut self, now_ns: i64, force: bool) -> Result<Vec<CommitUnit>, StreamError> {
        let now_ns = self.monotonic(now_ns);
        if self.pending.is_empty() {
            return Ok(Vec::new());
        }
        let aged = self
            .pending_since_ns
            .is_some_and(|since| now_ns.saturating_sub(since) >= self.config.batch_interval_ns);
        if !force && !aged && self.pending.len() < self.config.batch_rows {
            return Ok(Vec::new());
        }

        let pending = std::mem::take(&mut self.pending);
        self.pending_since_ns = None;

        let mut groups: BTreeMap<String, Vec<PendingBar>> = BTreeMap::new();
        for entry in pending {
            let domain_path = bars_partition_bucketed(
                entry.bar.market(),
                entry.bar.tf(),
                self.config.session.date_iso(),
                entry.bar.instrument_id().as_str(),
                self.config.bucket_count,
            )?;
            let partition = layout::from_domain_partition(BARS_DATASET, &domain_path)?;
            groups.entry(partition).or_default().push(entry);
        }

        let mut units = Vec::with_capacity(groups.len());
        for (partition, mut rows) in groups {
            rows.sort_by(|left, right| {
                left.bar
                    .instrument_id()
                    .as_str()
                    .cmp(right.bar.instrument_id().as_str())
                    .then(
                        left.bar
                            .interval_start_ns()
                            .cmp(&right.bar.interval_start_ns()),
                    )
                    .then(left.bar.revision().cmp(&right.bar.revision()))
            });
            let batch = bars_batch(&rows)?;
            units.push(CommitUnit {
                partition,
                batch,
                source_revisions: source_revisions(&rows, self.config.session.date_iso()),
            });
        }
        Ok(units)
    }

    /// Records a successful commit in the counters.
    pub fn record_commit(&mut self, rows: usize) {
        self.counters.rows_committed = self.counters.rows_committed.saturating_add(rows as u64);
        self.counters.generations_committed = self.counters.generations_committed.saturating_add(1);
    }
}

/// `kis-ws:<tr>:<session_date>:<first>-<last>` per contributing TR, sorted.
///
/// The ordinal range names the frames this generation came from, counted from
/// the first frame of the run. Sorted and de-duplicated so the same input
/// produces the same manifest bytes.
fn source_revisions(rows: &[PendingBar], date_iso: &str) -> Vec<String> {
    let mut spans: BTreeMap<&'static str, (u64, u64)> = BTreeMap::new();
    for row in rows {
        let span = spans
            .entry(row.tr_id)
            .or_insert((row.frame_ordinal, row.frame_ordinal));
        span.0 = span.0.min(row.frame_ordinal);
        span.1 = span.1.max(row.frame_ordinal);
    }
    spans
        .into_iter()
        .map(|(tr, (first, last))| format!("{SOURCE_ID}:{tr}:{date_iso}:{first}-{last}"))
        .collect()
}

/// Builds the `bars.v1` record batch for one partition.
fn bars_batch(rows: &[PendingBar]) -> Result<RecordBatch, StreamError> {
    let schema = Arc::new(bars_schema(Timeframe::S1));
    let mut instrument = Vec::with_capacity(rows.len());
    let mut market = Vec::with_capacity(rows.len());
    let mut ts = Vec::with_capacity(rows.len());
    let mut open = Vec::with_capacity(rows.len());
    let mut high = Vec::with_capacity(rows.len());
    let mut low = Vec::with_capacity(rows.len());
    let mut close = Vec::with_capacity(rows.len());
    let mut price_scale = Vec::with_capacity(rows.len());
    let mut volume = Vec::with_capacity(rows.len());
    let mut turnover = Vec::with_capacity(rows.len());
    let mut available = Vec::with_capacity(rows.len());
    let mut quality = Vec::with_capacity(rows.len());
    let mut source = Vec::with_capacity(rows.len());
    let mut revision = Vec::with_capacity(rows.len());

    for row in rows {
        let bar = &row.bar;
        let (Some(o), Some(h), Some(l), Some(c)) = (bar.open(), bar.high(), bar.low(), bar.close())
        else {
            return Err(StreamError::BarRow {
                reason: format!(
                    "{} at {} is {} and has no prices; only TRADED bars are written",
                    bar.instrument_id(),
                    bar.interval_start_ns(),
                    bar.status().code()
                ),
            });
        };
        let scale = o.scale();
        if h.scale() != scale || l.scale() != scale || c.scale() != scale {
            return Err(StreamError::BarRow {
                reason: format!(
                    "{} at {} mixes price scales",
                    bar.instrument_id(),
                    bar.interval_start_ns()
                ),
            });
        }
        let Some(bar_volume) = bar.volume() else {
            return Err(StreamError::BarRow {
                reason: format!(
                    "{} at {} is TRADED with no volume",
                    bar.instrument_id(),
                    bar.interval_start_ns()
                ),
            });
        };
        if bar_volume.scale() != 0 {
            return Err(StreamError::BarRow {
                reason: format!(
                    "{} at {} reports volume at scale {}; the bars schema has no volume scale \
                     column and a share count is an integer",
                    bar.instrument_id(),
                    bar.interval_start_ns(),
                    bar_volume.scale()
                ),
            });
        }

        instrument.push(bar.instrument_id().as_str().to_string());
        market.push(bar.market().code().to_string());
        ts.push(bar.interval_start_ns());
        open.push(o.raw());
        high.push(h.raw());
        low.push(l.raw());
        close.push(c.raw());
        price_scale.push(scale);
        volume.push(bar_volume.raw());
        // Turnover shares the price scale by construction in `TickAggregator`;
        // anything else would need a scale column the schema does not have, so
        // it stays absent instead of being written at the wrong magnitude.
        turnover.push(
            bar.turnover()
                .filter(|value| value.scale() == scale)
                .map(|value| value.raw()),
        );
        available.push(row.available_at_ns);
        quality.push(
            if bar.coverage_gap() {
                Quality::Degraded
            } else {
                Quality::Healthy
            }
            .code()
            .to_string(),
        );
        source.push(SOURCE_ID.to_string());
        revision.push(bar.revision());
    }

    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(instrument)),
        Arc::new(StringArray::from(market)),
        Arc::new(Int64Array::from(ts)),
        Arc::new(Int64Array::from(open)),
        Arc::new(Int64Array::from(high)),
        Arc::new(Int64Array::from(low)),
        Arc::new(Int64Array::from(close)),
        Arc::new(UInt8Array::from(price_scale)),
        Arc::new(Int64Array::from(volume)),
        Arc::new(Int64Array::from(turnover)),
        Arc::new(Int64Array::from(available)),
        Arc::new(StringArray::from(quality)),
        Arc::new(StringArray::from(source)),
        Arc::new(UInt32Array::from(revision)),
    ];
    Ok(RecordBatch::try_new(schema, columns)?)
}

/// Commits [`CommitUnit`]s, tracking each partition's committed generation.
///
/// The generation is the lake's compare-and-swap guard: a writer that guesses
/// it overwrites another writer's work. It is read from `CURRENT` the first
/// time a partition is touched and carried forward from each returned manifest
/// afterwards, so a restart re-reads rather than assuming.
///
/// This is synchronous `std::fs` on purpose — the lake commit is fsync-bound
/// and has no async form; the caller keeps it off the reactor thread.
#[derive(Debug)]
pub struct LakeWriter {
    root: PathBuf,
    writer_id: String,
    generations: BTreeMap<String, u64>,
}

impl LakeWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> LakeWriter {
        LakeWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            generations: BTreeMap::new(),
        }
    }

    /// Lake root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Commits one unit and returns its manifest.
    pub fn commit(&mut self, unit: &CommitUnit) -> Result<GenerationManifest, StreamError> {
        let expected_prev = match self.generations.get(&unit.partition) {
            Some(generation) => *generation,
            None => {
                let partition_dir =
                    layout::partition_dir(&self.root, BARS_DATASET, &unit.partition)?;
                layout::read_current(&partition_dir)?.unwrap_or(0)
            }
        };
        let batches = [unit.batch.clone()];
        let manifest = commit_partition(&CommitRequest {
            root: &self.root,
            dataset: BARS_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: BARS_V1,
            key_columns: &BARS_COMMIT_KEY,
            expected_prev,
            writer_id: &self.writer_id,
            source_revisions: &unit.source_revisions,
        })?;
        self.generations
            .insert(unit.partition.clone(), manifest.generation());
        tracing::info!(
            partition = %unit.partition,
            generation = manifest.generation(),
            rows = unit.rows(),
            "1-second bars committed"
        );
        Ok(manifest)
    }
}
