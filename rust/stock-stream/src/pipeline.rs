//! Frames in, 1-second bars and a live book out.
//!
//! ```text
//!  SessionEvent::Frame
//!        │
//!        ▼
//!  kis::frame::parse_frame ──┬─ Trade  ─▶ dedup ─▶ TickAggregator ─▶ BarEvent
//!        │                   │                                        │
//!        │                   └─ Quote  ─▶ quote::normalize ─▶ latest book
//!        │                                        │ (persist_quotes)
//!        │                                        └─▶ quotes::QuoteSeconds ─▶ QuoteCommitUnit
//!        │
//!        └─ control JSON (subscribe ACK) ─▶ rt_cd checked, never parsed as market data
//!
//!  BarEvent::{Finalized,Revised} ─▶ LakeWriter ─▶ stock_lake::commit_partition_recovering
//!  QuoteCommitUnit               ─▶ quotes::QuoteWriter ─▶ stock_lake::commit_partition_recovering
//! ```
//!
//! The book's end-of-second persistence (the `quotes` dataset) is
//! [`crate::quotes`]'s: its row, its close rules and its writer. This module
//! only hands each normalized book to it and builds the commit units.
//!
//! # Nothing here is re-implemented
//!
//! The parser, the book normalizer and the aggregator are
//! [`stock_provider`]'s; de-duplication and sequence state are
//! [`stock_feed`]'s; the atomic Parquet generation is [`stock_lake`]'s. This
//! module is the wiring plus the decisions those kernels leave to a caller:
//! which instant is "now", which bars are honest enough to persist, which
//! partition a bar belongs in, and what a committed generation must contain.
//!
//! # A generation is a snapshot, not a delta
//!
//! `stock_lake` publishes one generation at a time and a reader sees **only**
//! the files that generation's manifest names. Committing just the newest bars
//! would therefore make generation `n+1` erase every bar of generation `n`.
//! [`LakeWriter`] keeps the session's rows per partition, seeds them from the
//! committed generation on first touch (so a restart continues rather than
//! truncates), and writes the whole accumulated set every time. The rows are
//! held in a `BTreeMap` keyed by the bar identity, so the batch is in canonical
//! order and a restart produces byte-identical output to an uninterrupted run.
//!
//! # The clock is an argument
//!
//! Every entry point takes `now_ns`. The pipeline never reads a clock, so a
//! replay of the same frames with the same instants produces the same bars and
//! the same manifests. That instant is also what a committed row records as its
//! delivery: `pit_available_at_ns` (when we learned the bar was complete) and,
//! in `bars.v2`, `ingested_at_ns` (when we received it) — the same reading for a
//! bar this pipeline aggregated out of prints we received, and the reason a
//! replay can reproduce delivery instead of re-dating it.
//!
//! # Which bars are written
//!
//! Only [`BarStatus::Traded`] bars reach Parquet. Both bar schema versions
//! declare open/high/low/close **non-nullable**, and a `NO_TRADE` or `MISSING`
//! second has no prices: writing `0` there is exactly the "missing degraded to zero"
//! that `stock_domain::quality` exists to prevent. The two are counted
//! ([`PipelineCounters::bars_no_trade`], [`PipelineCounters::bars_missing`]) and
//! logged, so an empty partition is distinguishable from a lost feed.
//!
//! An empty second is [`BarStatus::NoTrade`] only when the feed was confirmed
//! alive across it in **event** time, and [`BarStatus::Missing`] otherwise.
//! Liveness is the feed's, not the instrument's: a print of **any** instrument
//! on the same trade TR carries a market timestamp, and proves that feed alive
//! at that instant for every instrument it carries
//! ([`TickAggregator::heartbeat`]). So a quiet instrument on a live feed simply
//! did not trade — its silent seconds are `NO_TRADE` and its last print keeps
//! its quality — while a silence of the whole TR longer than
//! [`PipelineConfig::feed_sla_ns`] is an outage: the seconds it overlaps are
//! `MISSING`, and a traded second it touches is written `DEGRADED`. Nothing
//! else is evidence: a KIS realtime stream sends nothing at all between prints,
//! its `PINGPONG` keepalive is a transport frame carrying no market timestamp,
//! and a quote or an NXT print is another subscription, which can flow while
//! the trade TR is dead. Calling a second "empty" on that evidence would assert
//! an observation nobody made.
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
//!
//! # Top of book from the trade feed
//!
//! FIX-1021 §2-5: the collector subscribes the book feed (`H0STASP0` ten levels,
//! `HDFSASP0` level 1) for a held name only (`crate::hot`, "The book is for held
//! names"); every other name rides its trade feed alone, and each of its prints
//! carries the best bid and ask with their sizes. Once the collector has stated
//! which instruments the book feed carries ([`Pipeline::set_book_symbols`]),
//! every KRX or overseas print of any other instrument is also taken as a
//! one-level book (`stock_provider::quote::normalize_trade_top`,
//! `normalize_overseas_trade_top`) through the same path as a book frame — the
//! latest book in memory and, with `persist_quotes`, the `quotes` rows. One
//! source of the book per name: an instrument granted the book feed takes its
//! book from it alone.
//!
//! # One bad bar is not a dead process
//!
//! A row that cannot be built (a price scale that disagrees with itself, a
//! fractional share count) is counted in [`PipelineCounters::bar_errors`] and
//! skipped; so is a print that is no trade (a non-positive price or size, in
//! [`PipelineCounters::trade_errors`]). Only a lake failure stops the caller: losing one second is a data
//! gap, losing the writer is a data loss.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, BooleanArray, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array,
};
use stock_data::resample::{SessionContext, SessionPolicy};
use stock_domain::arrow_schema::{Timeframe, bars_schema, bars_schema_v2};
use stock_domain::instrument::InstrumentId;
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_feed::IdScheme;
use stock_feed::dedup::{DedupKey, DedupStore, EventRef, Verdict};
use stock_feed::sequence::{SeqState, SeqTracker};
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::d1_session::{self, SessionReport};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{QuarantineReason, StringEq, Verify, read_files_where, read_partition};
// The generation a one-instrument read hands back (`CommittedOne::files`).
pub use stock_lake::reader::GenerationFiles;
// Re-exported: a consumer of a committed generation has to be able to name the
// version it read without depending on the lake crate itself.
pub use stock_lake::schema::{BARS_V1, BARS_V2};
use stock_provider::aggregate::{
    BarEvent, BarStatus, LiveBar, SessionRules, TickAggregator, Trade,
};
use stock_provider::kis::frame::{
    KisRecord, NXT_TRADE_TR_ID, OVERSEAS_QUOTE_TR_ID, OVERSEAS_TRADE_TR_ID, QUOTE_TR_ID,
    SessionClock, TRADE_TR_ID, VENUE_KRX, VENUE_OVERSEAS, parse_frame,
};
use stock_provider::quote::{
    CanonicalQuote, QuoteQualityKind, Venue, normalize, normalize_overseas,
    normalize_overseas_trade_top, normalize_trade_top,
};
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::Venue as SymbolVenue;

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::quotes::{Observed, QuoteCommitUnit, QuoteRow, QuoteSeconds, quote_commit_units};
use crate::session::Subscription;

mod checkpoint;
pub use checkpoint::PipelineCheckpoint;
pub(crate) use checkpoint::checkpoint_identity;

/// Dataset the 1-second bars are committed to.
pub const BARS_DATASET: &str = "bars";
/// Commit key: the bar identity of `IMP-50-DATA.md` §8 that lives in the row.
pub const BARS_COMMIT_KEY: [&str; 3] = ["instrument_id", "ts_ns", "revision"];
/// `source_id` column value for everything this crate writes.
pub const SOURCE_ID: &str = "kis-ws";
/// Provider id used as the de-duplication source.
pub const DEDUP_SOURCE: &str = "kis_ws";
/// Provider identity a symbol-master lookup is made under.
///
/// The master keys mappings by `(provider, venue, symbol)`, so the id the
/// bootstrap registered has to be the id this pipeline asks with; a mismatch is
/// an `UNKNOWN` verdict, not a silent fallback to some other provider's naming.
pub const PROVIDER_ID: &str = "kis";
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

const NS_PER_SEC: i64 = 1_000_000_000;

/// Everything the pipeline needs that is not a frame.
#[derive(Clone, Debug)]
pub struct PipelineConfig {
    /// Session the frames belong to; supplies the market, date and local midnight.
    pub session: SessionSpec,
    /// Session contract, handed verbatim to every aggregator.
    pub rules: SessionRules,
    /// Grace for a late tick to revise a closed bar.
    pub late_grace_ns: i64,
    /// Longest event-time silence that still counts as a live feed.
    pub feed_sla_ns: i64,
    /// Book staleness tolerance: a book received later than this after its
    /// event time is `STALE`. It is also how long past its end a persisted
    /// quote second waits for a book still in flight before it closes on time
    /// alone (`quotes` module doc) — a later one would arrive stale anyway.
    pub quote_sla_ns: i64,
    /// Whether each normalized book is also reduced to one end-of-second row
    /// per instrument for the `quotes` dataset ([`Pipeline::take_ready_quotes`]).
    ///
    /// Off by default: a pipeline nobody drains must not accumulate rows. The
    /// collector turns it on with `--quotes`, the flag that subscribes the book.
    pub persist_quotes: bool,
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
    /// Provider identity used for symbol-master lookups.
    pub provider_id: String,
    /// Symbol master, when this pipeline writes canonical ids.
    ///
    /// Fixed for the life of the [`Pipeline`]: `Pipeline::new` takes the config
    /// by value and exposes no way back to it, so a session cannot toggle the
    /// scheme half way through and leave one partition holding both spellings.
    ///
    /// `None` (the default) keeps the raw provider symbol as the
    /// `instrument_id`, exactly as every generation on disk holds it today.
    /// `Some` turns every print through
    /// [`Resolver::resolve`](stock_symbol::resolver::Resolver::resolve) and
    /// **drops** the ones that come back `UNKNOWN` or `AMBIGUOUS` — a bar the
    /// pipeline cannot attribute is a missing second, and inventing an id for it
    /// would give one security two permanent identities
    /// (GPT-PROPOSAL-0003 §1). The two modes are tagged in
    /// [`CommitUnit::source_revisions`] so one generation never mixes them.
    pub resolver: Option<Arc<dyn Resolver>>,
}

impl PipelineConfig {
    /// Defaults for one session, KR or US.
    ///
    /// `SessionPolicy::RegularOnly` is deliberate — an auction or an
    /// extended-hours print carries no continuous-market liquidity and would
    /// distort a 1-second bar that execution reads. The aggregator reports
    /// refused prints through [`TickAggregator::excluded_by_policy`], so the
    /// exclusion is visible rather than silent.
    pub fn for_session(session: SessionSpec) -> PipelineConfig {
        let rules = SessionRules {
            policy: SessionPolicy::RegularOnly,
            session: SessionContext {
                hours: Some(session.hours()),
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
            quote_sla_ns: DEFAULT_QUOTE_SLA_NS,
            persist_quotes: false,
            stale_after_ns: DEFAULT_STALE_AFTER_NS,
            dedup_ttl_ns: DEFAULT_DEDUP_TTL_NS,
            batch_rows: DEFAULT_BATCH_ROWS,
            batch_interval_ns: DEFAULT_BATCH_INTERVAL_NS,
            bucket_count: INTRADAY_DEFAULT_BUCKETS,
            provider_id: PROVIDER_ID.to_string(),
            resolver: None,
        }
    }

    /// How this pipeline spells instrument ids.
    ///
    /// Derived from the resolver rather than configured separately: a second
    /// switch could disagree with the thing that actually rewrites the ids.
    pub fn id_scheme(&self) -> IdScheme {
        match self.resolver {
            Some(_) => IdScheme::Canonical,
            None => IdScheme::Raw,
        }
    }
}

/// What the pipeline has seen. Every field is a fact, not an estimate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineCounters {
    /// Lines handed to [`Pipeline::on_frame`].
    pub frames: u64,
    /// Subscribe/unsubscribe acknowledgements (JSON, not market data).
    pub control_messages: u64,
    /// Acknowledgements whose `rt_cd` was not `0` — a feed we asked for and did
    /// not get.
    pub control_rejected: u64,
    /// Lines the parser refused.
    pub parse_failures: u64,
    /// Records decoded.
    pub records: u64,
    /// Records for a market this pipeline is not configured for.
    pub market_mismatch: u64,
    /// Records the de-duplication store had already seen.
    pub duplicates: u64,
    /// Records whose identity clashed with different bytes.
    pub conflicts: u64,
    /// Live de-duplication slots (bounded by the TTL sweep).
    pub dedup_slots: u64,
    /// Transport keepalives observed. They prove the socket, never the feed.
    pub keepalives: u64,
    /// Prints pushed into an aggregator.
    pub trades: u64,
    /// NXT prints observed but not aggregated (see the module docs).
    pub nxt_prints_unaggregated: u64,
    /// Book snapshots normalized.
    pub quotes: u64,
    /// Book snapshots the normalizer refused.
    pub quotes_rejected: u64,
    /// Books normalized `CROSSED` — a quality event: no usable quote.
    pub quotes_crossed: u64,
    /// Books normalized `ONE_SIDED` — a quality event: no two-sided quote.
    pub quotes_one_sided: u64,
    /// Books normalized `EMPTY` — a quality event: no quote at all.
    pub quotes_empty: u64,
    /// End-of-second book rows closed for the `quotes` dataset.
    pub quote_rows_closed: u64,
    /// Books for a second that had already closed; not written.
    pub quotes_late: u64,
    /// Books that could not be turned into a row; skipped, not fatal.
    pub quote_row_errors: u64,
    /// Quote rows handed to the quote writer.
    pub quote_rows_committed: u64,
    /// Quote generations committed.
    pub quote_generations_committed: u64,
    /// Traded seconds closed for the first time — the rows that get written.
    pub bars_finalized: u64,
    /// Traded seconds corrected inside the grace window (`revision + 1`).
    pub bars_revised: u64,
    /// Closed seconds with a confirmed live feed and no print.
    pub bars_no_trade: u64,
    /// Closed seconds whose coverage was not confirmed.
    pub bars_missing: u64,
    /// Bars that could not be turned into a row; skipped, not fatal.
    pub bar_errors: u64,
    /// Prints that could not be turned into a trade (a non-positive price or
    /// size); skipped, not fatal (review E3-1). Absent from a record written
    /// before it: zero.
    #[serde(default)]
    pub trade_errors: u64,
    /// Records whose symbol the master does not map at the print's instant.
    /// No bar is produced for them (fail-honest); they are not zeros.
    pub unresolved: u64,
    /// Records whose symbol more than one instrument claimed at that instant.
    /// Also no bar: picking one would attribute a print to the wrong security.
    pub ambiguous: u64,
    /// Prints the session policy refused.
    pub outside_session: u64,
    /// Ticks that arrived after their bar's grace window closed.
    pub late_beyond_grace: u64,
    /// Rows handed to the lake writer.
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
        /// Set when the server refused the request this acknowledges, naming
        /// its feed. Which request that was — a subscribe or an unsubscribe —
        /// the pipeline cannot tell: it never sees the requests. The session
        /// matches the answer to what it sent and reports it as
        /// [`crate::session::SessionEvent::Acknowledged`], and that is what a
        /// caller acts on (GPT-AUTO-CHECK B-0016: a refused unsubscribe is not
        /// a refused subscribe). This field is the count's evidence only.
        rejected: Option<Subscription>,
    },
    /// The line was refused. `code` is a [`StreamError::code`] value.
    Rejected {
        /// Error code, safe to log and count.
        code: &'static str,
    },
}

/// One committed bar row, in the exact column order of `bars.v2` (`bars.v1` is
/// the same list without the trailing `ingested_at_ns`).
///
/// A row type rather than an Arrow batch because the writer has to *merge*:
/// keeping the session's rows in a keyed map is what makes a generation a
/// snapshot and a restart byte-identical to a continuous run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarRow {
    /// Permanent instrument identity.
    pub instrument_id: String,
    /// Market code.
    pub market: String,
    /// Interval start (the bar's label).
    pub ts_ns: i64,
    /// Open, in raw ticks at `price_scale`.
    pub open: i64,
    /// High, in raw ticks.
    pub high: i64,
    /// Low, in raw ticks.
    pub low: i64,
    /// Close, in raw ticks.
    pub close: i64,
    /// Decimal places the four prices carry.
    pub price_scale: u8,
    /// Traded size (integer count).
    pub volume: i64,
    /// Traded value at `price_scale`, absent when the aggregator had none.
    pub turnover: Option<i64>,
    /// Instant the bar became knowable to us.
    pub pit_available_at_ns: i64,
    /// `HEALTHY`, or `DEGRADED` when a confirmed outage overlapped the second.
    pub quality: String,
    /// Always [`SOURCE_ID`] here.
    pub source_id: String,
    /// `0` on first close, `+1` per in-grace correction.
    pub revision: u32,
    /// Instant this process received the bar — the `bars.v2` column.
    ///
    /// `Some` for every row this pipeline produced. `None` means the row came
    /// out of a `bars.v1` generation, which has no such column: the receipt
    /// instant of those rows was never written down, and it is left absent
    /// rather than backfilled from the commit instant or from a clock read now.
    pub ingested_at_ns: Option<i64>,
}

impl BarRow {
    /// The commit key: `(instrument_id, ts_ns, revision)`.
    pub fn key(&self) -> (String, i64, u32) {
        (self.instrument_id.clone(), self.ts_ns, self.revision)
    }

    /// Whether two rows describe the same bar.
    ///
    /// Everything except the two delivery clocks — `pit_available_at_ns`, which
    /// records **when we learned the bar was complete**, and `ingested_at_ns`,
    /// **when we received it**. A restart legitimately learns the same bar at a
    /// different instant, and that must not look like a contradiction; the
    /// merge keeps the row already committed, so the first receipt stands.
    ///
    /// Destructured so that a column added later fails to compile here instead
    /// of silently dropping out of the comparison.
    pub fn same_bar(&self, other: &BarRow) -> bool {
        let Self {
            instrument_id,
            market,
            ts_ns,
            open,
            high,
            low,
            close,
            price_scale,
            volume,
            turnover,
            pit_available_at_ns: _,
            quality,
            source_id,
            revision,
            ingested_at_ns: _,
        } = self;
        instrument_id == &other.instrument_id
            && market == &other.market
            && ts_ns == &other.ts_ns
            && open == &other.open
            && high == &other.high
            && low == &other.low
            && close == &other.close
            && price_scale == &other.price_scale
            && volume == &other.volume
            && turnover == &other.turnover
            && quality == &other.quality
            && source_id == &other.source_id
            && revision == &other.revision
    }

    /// One closed bar as a row, stamped with the instant the pipeline observed
    /// the close.
    ///
    /// `observed_at_ns` is the caller's clock reading for the frame (or idle
    /// tick) that closed the bar — the pipeline reads no clock of its own. It
    /// fills **both** delivery columns, and that is a fact about a bar we
    /// aggregate ourselves rather than a copy for its own sake: a second we
    /// built out of prints we received became knowable to us and was received
    /// by us at the same instant. Any other number would be invented, and
    /// `pit_available_at_ns` alone cannot survive a merge as a per-row clock
    /// (`stock_lake` manifests carry one commit instant per generation).
    fn from_bar(bar: &LiveBar, observed_at_ns: i64) -> Result<BarRow, StreamError> {
        let (Some(open), Some(high), Some(low), Some(close)) =
            (bar.open(), bar.high(), bar.low(), bar.close())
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
        let scale = open.scale();
        if high.scale() != scale || low.scale() != scale || close.scale() != scale {
            return Err(StreamError::BarRow {
                reason: format!(
                    "{} at {} mixes price scales",
                    bar.instrument_id(),
                    bar.interval_start_ns()
                ),
            });
        }
        let Some(volume) = bar.volume() else {
            return Err(StreamError::BarRow {
                reason: format!(
                    "{} at {} is TRADED with no volume",
                    bar.instrument_id(),
                    bar.interval_start_ns()
                ),
            });
        };
        if volume.scale() != 0 {
            return Err(StreamError::BarRow {
                reason: format!(
                    "{} at {} reports volume at scale {}; the bars schema has no volume scale \
                     column and a share count is an integer",
                    bar.instrument_id(),
                    bar.interval_start_ns(),
                    volume.scale()
                ),
            });
        }

        Ok(BarRow {
            instrument_id: bar.instrument_id().as_str().to_string(),
            market: bar.market().code().to_string(),
            ts_ns: bar.interval_start_ns(),
            open: open.raw(),
            high: high.raw(),
            low: low.raw(),
            close: close.raw(),
            price_scale: scale,
            volume: volume.raw(),
            // Turnover shares the price scale by construction in
            // `TickAggregator`; anything else would need a scale column the
            // schema does not have, so it stays absent rather than being
            // written at the wrong magnitude.
            turnover: bar
                .turnover()
                .filter(|value| value.scale() == scale)
                .map(Fixed::raw),
            pit_available_at_ns: observed_at_ns,
            quality: if bar.coverage_gap() {
                Quality::Degraded
            } else {
                Quality::Healthy
            }
            .code()
            .to_string(),
            source_id: SOURCE_ID.to_string(),
            revision: bar.revision(),
            ingested_at_ns: Some(observed_at_ns),
        })
    }
}

/// The `id-scheme:` entry of a lineage list, when it carries exactly one.
///
/// `None` means the generation predates the marker — it is a raw-symbol
/// generation by construction, because the marker was added with the canonical
/// path. More than one is a generation that already mixed the schemes, which is
/// the thing this check exists to stop, so it is reported rather than resolved.
pub(crate) fn id_scheme_of(revisions: &[String]) -> Result<Option<String>, String> {
    let mut found: Vec<&str> = revisions
        .iter()
        .filter_map(|entry| entry.strip_prefix(stock_symbol::ID_SCHEME_MARKER_PREFIX))
        .collect();
    found.sort_unstable();
    found.dedup();
    match found.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some((*one).to_string())),
        many => Err(many.join(" + ")),
    }
}

/// Refuses a merge that would put two id spellings in one generation.
///
/// `committed` is the scheme the partition's committed generation declares
/// (`None` = nothing committed yet), `source_revisions` the lineage of the rows
/// about to be merged. Both writers call this **before** merging: afterwards
/// the committed and the session rows are one map and the mixture is made.
pub(crate) fn check_id_scheme(
    partition: &str,
    generation: u64,
    committed: Option<&str>,
    source_revisions: &[String],
) -> Result<(), StreamError> {
    let Some(committed) = committed else {
        // Either nothing is committed, or the committed generation predates
        // the marker. A generation without the marker is raw by
        // construction, and the writer's load has already recorded that as
        // `raw`.
        return Ok(());
    };
    let current =
        id_scheme_of(source_revisions).map_err(|mixed| StreamError::IdSchemeMismatch {
            partition: partition.to_string(),
            generation,
            committed: committed.to_string(),
            current: mixed,
        })?;
    // A unit always carries the marker (`Pipeline::take_ready` and
    // `Pipeline::take_ready_quotes` add it), so its absence means the caller
    // built the unit by hand; treat that as the default spelling rather than as
    // permission to skip the check.
    let current = current.unwrap_or_else(|| IdScheme::Raw.code().to_string());
    if current != committed {
        return Err(StreamError::IdSchemeMismatch {
            partition: partition.to_string(),
            generation,
            committed: committed.to_string(),
            current,
        });
    }
    Ok(())
}

/// A bar waiting to be committed, with the provenance the manifest needs.
#[derive(Clone, Debug)]
struct PendingBar {
    bar: LiveBar,
    /// Caller's clock reading for the frame or idle tick that closed the bar.
    observed_at_ns: i64,
    tr_id: &'static str,
}

/// Whether a closed bar is a first close or a correction.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum BarKind {
    Finalized,
    Revised,
}

/// One partition's worth of new rows, ready for [`LakeWriter::commit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitUnit {
    /// Partition relative to the dataset, e.g. `market=KR/tf=S1/date=…/bucket=07`.
    pub partition: String,
    /// New rows, sorted by `(instrument_id, ts_ns, revision)`.
    pub rows: Vec<BarRow>,
    /// Upstream provenance contributed by these rows, deterministic order.
    pub source_revisions: Vec<String>,
}

impl CommitUnit {
    /// New rows in this unit.
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
}

/// One instrument's aggregator plus the feed that drives it.
#[derive(Clone, Debug)]
struct InstrumentAggregator {
    aggregator: TickAggregator,
    tr_id: &'static str,
}

/// An instrument's last print as the socket carried it — the desk's live
/// price (`crate::live`), never a bar: the session policy that keeps an
/// auction or extended-hours print out of the `S1` bars does not apply to
/// "what did it last trade at".
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LastPrint {
    /// Price, raw.
    pub price: i64,
    /// Its scale.
    pub price_scale: u8,
    /// The print's market time.
    pub occurred_at_ns: i64,
    /// When the frame was processed.
    pub received_ns: i64,
}

/// The frame pipeline.
#[derive(Debug)]
pub struct Pipeline {
    config: PipelineConfig,
    aggregators: BTreeMap<String, InstrumentAggregator>,
    quotes: BTreeMap<String, CanonicalQuote>,
    /// The wire ticker a book arrived under → the instrument its book is held
    /// as (the resolver's id; the ticker itself without a resolver).
    quote_keys: BTreeMap<String, String>,
    prints: BTreeMap<String, LastPrint>,
    quote_seconds: QuoteSeconds,
    /// Per instrument, the second of prints still open, and the closed flow rows
    /// (`crate::flow`, SB-64).
    flow_seconds: crate::flow::FlowSeconds,
    /// The session's large prints waiting for a commit (`crate::large_prints`, DESK-1018 §5.2).
    large_prints: crate::large_prints::LargePrints,
    dedup: DedupStore,
    sequence: SeqTracker,
    pending: Vec<PendingBar>,
    pending_since_ns: Option<i64>,
    last_now_ns: Option<i64>,
    last_evict_second: Option<i64>,
    counters: PipelineCounters,
    krx_venue: Venue,
    overseas_venue: Venue,
    /// The latest market event time seen on each trade TR — how far each feed
    /// is proven alive (`stream_coverage`, SB-47).
    tr_alive: BTreeMap<&'static str, i64>,
    /// The wire tickers granted the book feed ([`Pipeline::set_book_symbols`]); every other
    /// print's top of book is taken as its book (module doc, "Top of book from the trade feed").
    /// `None` until the collector states it: no print is taken as a book.
    book_symbols: Option<BTreeSet<String>>,
}

impl Pipeline {
    /// Builds a pipeline over a session.
    pub fn new(config: PipelineConfig) -> Result<Pipeline, StreamError> {
        let context = config.rules.session;
        if context.market != config.session.market()
            || context.is_trading_day != config.session.is_trading_day()
            || context.early_close != config.session.early_close()
            || context.hours() != config.session.hours()
        {
            return Err(StreamError::Config {
                field: "session rules",
                reason: "aggregation and backfill session boundaries disagree".into(),
            });
        }
        let ttl_by_class = BTreeMap::from([
            (TRADE_TR_ID.to_string(), config.dedup_ttl_ns),
            (NXT_TRADE_TR_ID.to_string(), config.dedup_ttl_ns),
            (QUOTE_TR_ID.to_string(), config.dedup_ttl_ns),
            (OVERSEAS_TRADE_TR_ID.to_string(), config.dedup_ttl_ns),
            (OVERSEAS_QUOTE_TR_ID.to_string(), config.dedup_ttl_ns),
        ]);
        let sequence = SeqTracker::new(
            config.stale_after_ns,
            stock_feed::sequence::MAX_BUFFERED_DELTAS,
        )?;
        Ok(Pipeline {
            dedup: DedupStore::with_id_scheme(ttl_by_class, config.id_scheme())?,
            sequence,
            aggregators: BTreeMap::new(),
            quotes: BTreeMap::new(),
            quote_keys: BTreeMap::new(),
            prints: BTreeMap::new(),
            quote_seconds: QuoteSeconds::default(),
            flow_seconds: crate::flow::FlowSeconds::default(),
            large_prints: crate::large_prints::LargePrints::default(),
            pending: Vec::new(),
            pending_since_ns: None,
            last_now_ns: None,
            last_evict_second: None,
            counters: PipelineCounters::default(),
            krx_venue: Venue::new(VENUE_KRX)?,
            overseas_venue: Venue::new(VENUE_OVERSEAS)?,
            book_symbols: None,
            tr_alive: BTreeMap::new(),
            config,
        })
    }

    /// Counters so far.
    pub const fn counters(&self) -> PipelineCounters {
        self.counters
    }

    /// The latest market event time seen on each trade TR (any instrument's
    /// print, attributed or not): how far each feed is proven alive — the
    /// source of `stream_coverage`'s `feed_alive_through_ns` (SB-47).
    pub fn tr_alive_through(&self) -> impl Iterator<Item = (&'static str, i64)> + '_ {
        self.tr_alive.iter().map(|(tr, at)| (*tr, *at))
    }

    /// Hash buckets per intraday partition.
    pub const fn bucket_count(&self) -> u16 {
        self.config.bucket_count
    }

    /// Latest book for an instrument, if one has been published.
    pub fn latest_quote(&self, instrument_id: &InstrumentId) -> Option<&CanonicalQuote> {
        self.quotes.get(instrument_id.as_str())
    }

    /// Latest book of a wire ticker (the key [`Pipeline::latest_print`] uses),
    /// if one has been published.
    pub fn latest_quote_of_ticker(&self, ticker: &str) -> Option<&CanonicalQuote> {
        let key = self.quote_keys.get(ticker).map_or(ticker, String::as_str);
        self.quotes.get(key)
    }

    /// Last print of an instrument, if one arrived (see [`LastPrint`]).
    pub fn latest_print(&self, instrument_id: &str) -> Option<LastPrint> {
        self.prints.get(instrument_id).copied()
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
        // The TTL sweep runs on the frame path, not only on an idle turn: a busy
        // feed never goes idle, and the dedup store would grow one slot per tick
        // for the whole session. Once per wall-clock second is enough to bound
        // it and costs one comparison per frame.
        self.sweep_dedup(now_ns)?;

        if line.trim_start().starts_with('{') {
            return Ok(self.on_control(line));
        }

        let clock = match SessionClock::new(self.config.session.midnight_ns(), now_ns) {
            Ok(clock) => clock,
            Err(err) => {
                self.counters.parse_failures = self.counters.parse_failures.saturating_add(1);
                tracing::warn!(
                    code = StreamError::from(err).code(),
                    "frame refused before parse"
                );
                return Ok(FrameOutcome::Rejected { code: "PROVIDER" });
            }
        };

        let records = match parse_frame(line, clock) {
            Ok(records) => records,
            Err(err) => {
                self.counters.parse_failures = self.counters.parse_failures.saturating_add(1);
                let error = StreamError::from(err);
                // The reason names the TR, the field and the offending value:
                // a realtime line is public market data (the only secret on this
                // socket, the approval key, travels in our requests, and the
                // JSON acks never reach this branch). Without it a refusal is
                // a counter nobody can act on.
                tracing::warn!(
                    code = error.code(),
                    tr = frame_tr_id(line),
                    reason = %bounded(&error.to_string(), REFUSAL_REASON_MAX),
                    "kis frame refused"
                );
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

    /// Advances the market-data staleness clock and expires dedup slots.
    ///
    /// Call this whenever time passed and **no market data arrived** — a quiet
    /// socket, a disconnect, or a transport keepalive
    /// ([`Pipeline::on_transport_keepalive`]). Only
    /// [`Pipeline::on_frame`] resets the silence, so a feed that answers
    /// `PINGPONG` on schedule while publishing no prints still goes
    /// [`SeqState::Stale`]: the connection is alive and the data is not, and
    /// those are different facts.
    pub fn on_idle(&mut self, now_ns: i64) -> Result<(), StreamError> {
        let now_ns = self.monotonic(now_ns);
        self.sequence.on_tick(now_ns)?;
        self.dedup.evict_expired(now_ns)?;
        self.counters.dedup_slots = self.dedup.len() as u64;
        Ok(())
    }

    /// A `PINGPONG` was answered: the transport is alive, the market data is
    /// not any fresher.
    ///
    /// Identical to [`Pipeline::on_idle`] and named separately because the
    /// distinction is the whole point — treating a keepalive as market-data
    /// activity is how a dead feed on a healthy socket stays `HEALTHY` forever.
    pub fn on_transport_keepalive(&mut self, now_ns: i64) -> Result<(), StreamError> {
        self.counters.keepalives = self.counters.keepalives.saturating_add(1);
        self.on_idle(now_ns)
    }

    /// Closes every open bar whose interval ends at or before `event_ns`.
    ///
    /// Not called on a timer: closing ahead of the tape would emit a
    /// `NO_TRADE`/`MISSING` second for every instrument every second. It is the
    /// end-of-run (or end-of-session) flush, so the last traded second of a
    /// session is written instead of being dropped with the process.
    pub fn close_bars_until(&mut self, event_ns: i64, now_ns: i64) -> Result<usize, StreamError> {
        let now_ns = self.monotonic(now_ns);
        let mut closed: Vec<(Vec<BarEvent>, &'static str)> = Vec::new();
        for entry in self.aggregators.values_mut() {
            closed.push((entry.aggregator.close_until(event_ns)?, entry.tr_id));
        }
        let produced = closed.iter().map(|(events, _)| events.len()).sum();
        for (events, tr_id) in closed {
            self.absorb(events, tr_id, now_ns);
        }
        Ok(produced)
    }

    /// A subscribe/unsubscribe acknowledgement.
    ///
    /// `rt_cd`, `tr_id` and `tr_key` are ours — we sent the TR and the key, and
    /// the return code is a fixed vocabulary. `msg1` is **provider text**: the
    /// server chooses its content and an acknowledgement body can echo the
    /// request, so it is reported as a digest and a length, never verbatim. The
    /// rest of the body (an encrypted-TR ack carries `output.key`/`iv`) is not
    /// read at all.
    fn on_control(&mut self, line: &str) -> FrameOutcome {
        self.counters.control_messages = self.counters.control_messages.saturating_add(1);
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return FrameOutcome::Control {
                rt_cd: None,
                rejected: None,
            };
        };
        let field = |parent: &str, name: &str| -> Option<String> {
            value
                .get(parent)
                .and_then(|node| node.get(name))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let rt_cd = field("body", "rt_cd");
        let tr_id = field("header", "tr_id");
        let tr_key = field("header", "tr_key");

        if rt_cd.as_deref().is_some_and(|code| code != "0") {
            self.counters.control_rejected = self.counters.control_rejected.saturating_add(1);
            let msg1 = field("body", "msg1").unwrap_or_default();
            tracing::error!(
                tr_id = tr_id.as_deref().unwrap_or("<absent>"),
                tr_key = tr_key.as_deref().unwrap_or("<absent>"),
                rt_cd = rt_cd.as_deref().unwrap_or("<absent>"),
                // `msg_cd` is a fixed KIS code (OPSP0002, ...); `msg1` is free
                // provider text and only its shape is reported.
                msg_cd = field("body", "msg_cd").as_deref().unwrap_or("<absent>"),
                msg1_len = msg1.len(),
                msg1_sha = %crate::short_digest(msg1.as_bytes()),
                "KIS refused a subscription"
            );
            let rejected = match (tr_id, tr_key) {
                (Some(tr_id), Some(tr_key)) => Subscription::new(tr_id, tr_key).ok(),
                _ => None,
            };
            return FrameOutcome::Control { rt_cd, rejected };
        }
        FrameOutcome::Control {
            rt_cd,
            rejected: None,
        }
    }

    /// Expires de-duplication slots at most once per wall-clock second.
    fn sweep_dedup(&mut self, now_ns: i64) -> Result<(), StreamError> {
        let second = now_ns.div_euclid(NS_PER_SEC);
        if self.last_evict_second != Some(second) {
            self.last_evict_second = Some(second);
            self.dedup.evict_expired(now_ns)?;
        }
        self.counters.dedup_slots = self.dedup.len() as u64;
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
                NXT_TRADE_TR_ID,
                frame.instrument_id().as_str(),
                frame.pit().occurred_at_ns(),
                frame.raw().join("^"),
            ),
            KisRecord::Quote(frame) => (
                QUOTE_TR_ID,
                frame.instrument_id().as_str(),
                frame.pit().occurred_at_ns(),
                frame.raw().join("^"),
            ),
            KisRecord::OverseasTrade(frame) => (
                OVERSEAS_TRADE_TR_ID,
                frame.instrument_id().as_str(),
                frame.pit().occurred_at_ns(),
                frame.raw().join("^"),
            ),
            KisRecord::OverseasQuote(frame) => (
                OVERSEAS_QUOTE_TR_ID,
                frame.instrument_id().as_str(),
                frame.pit().occurred_at_ns(),
                frame.raw().join("^"),
            ),
        };

        let key = DedupKey::from_event(&EventRef {
            source_id: DEDUP_SOURCE,
            source_event_id: None,
            revision: None,
            supersedes: None,
            semantic_kind: tr_id,
            instrument_id: Some(instrument_id),
            occurred_at_ns,
            payload_canonical: canonical.as_bytes(),
        })?;

        let verdict = self.dedup.check(&key, now_ns)?;
        self.counters.dedup_slots = self.dedup.len() as u64;
        match verdict {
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

    /// One print that is no trade (a non-positive price or size): counted and
    /// skipped — one bad print is not a dead collector (module doc, review
    /// E3-1). No bar event.
    fn trade_error(&mut self, err: &impl std::fmt::Display) -> usize {
        self.counters.trade_errors = self.counters.trade_errors.saturating_add(1);
        tracing::error!("print skipped: {err}");
        0
    }

    /// The wire tickers (trimmed, upper case: `crate::hot::HotSet::book_symbols`) whose book
    /// comes from the book feed; every other instrument's prints carry its book (module doc,
    /// "Top of book from the trade feed"). Restated after every allocation.
    pub fn set_book_symbols(&mut self, symbols: &BTreeSet<String>) {
        if self.book_symbols.as_ref() != Some(symbols) {
            self.book_symbols = Some(symbols.clone());
        }
    }

    /// Whether a print of `ticker` carries its book (module doc, "Top of book from the trade
    /// feed"): the collector has stated the book set and the ticker is not in it.
    fn print_is_book(&self, ticker: &str) -> bool {
        self.book_symbols
            .as_ref()
            .is_some_and(|symbols| !symbols.contains(ticker))
    }

    /// Sends one decoded record to its consumer. Returns the number of bar
    /// events produced.
    fn route(&mut self, record: KisRecord, now_ns: i64) -> Result<usize, StreamError> {
        match record {
            KisRecord::Trade(frame) => {
                if !self.market_matches(frame.market(), frame.instrument_id()) {
                    return Ok(0);
                }
                if self.print_is_book(frame.instrument_id().as_str()) {
                    let quote = normalize_trade_top(
                        frame.as_ref(),
                        &self.krx_venue,
                        now_ns,
                        self.config.quote_sla_ns,
                    );
                    self.take_book(
                        quote,
                        frame.instrument_id(),
                        frame.market(),
                        Some(SymbolVenue::Krx),
                        frame.pit().occurred_at_ns(),
                        TRADE_TR_ID,
                        now_ns,
                    );
                }
                let trade = match Trade::try_from(frame.as_ref()) {
                    Ok(trade) => trade,
                    Err(err) => return Ok(self.trade_error(&err)),
                };
                self.feed_alive(TRADE_TR_ID, trade.occurred_at_ns(), now_ns)?;
                let Some(trade) = self.canonicalise(trade, Some(SymbolVenue::Krx), TRADE_TR_ID)?
                else {
                    return Ok(0);
                };
                self.counters.trades = self.counters.trades.saturating_add(1);
                self.note_print(&trade, now_ns);
                let produced =
                    self.push_trade(&trade, frame.price().scale(), TRADE_TR_ID, now_ns)?;
                // SB-64: the print's aggressor side and 체결강도 into its second's flow.
                if frame.trade_volume().scale() == 0 {
                    let cttr = frame
                        .raw()
                        .get(stock_provider::kis::fields::index_of(
                            &stock_provider::kis::fields::TRADE_FIELDS,
                            "CTTR",
                        ))
                        .and_then(|text| crate::flow::decimal_raw(text, 2));
                    let buy = match frame.side() {
                        stock_provider::kis::frame::TradeSide::Buy => Some(true),
                        stock_provider::kis::frame::TradeSide::Sell => Some(false),
                        stock_provider::kis::frame::TradeSide::PreOpen => None,
                    };
                    let pit = frame.pit();
                    self.large_prints.observe(
                        trade.instrument_id().as_str(),
                        trade.market(),
                        crate::flow::SIDE_CCLD_DVSN,
                        crate::large_prints::Print {
                            occurred_at_ns: trade.occurred_at_ns(),
                            price_raw: frame.price().raw(),
                            price_scale: frame.price().scale(),
                            qty: frame.trade_volume().raw(),
                            buy,
                            available_at_ns: pit.available_at_ns(),
                            ingested_at_ns: pit.ingested_at_ns(),
                        },
                        now_ns,
                    );
                    self.flow_seconds.observe(
                        trade.instrument_id().as_str(),
                        trade.market(),
                        crate::flow::SIDE_CCLD_DVSN,
                        crate::flow::FlowPrint {
                            occurred_at_ns: trade.occurred_at_ns(),
                            volume: frame.trade_volume().raw(),
                            buy,
                            cttr,
                            available_at_ns: pit.available_at_ns(),
                            ingested_at_ns: pit.ingested_at_ns(),
                        },
                        now_ns,
                    );
                }
                Ok(produced)
            }
            KisRecord::OverseasTrade(frame) => {
                if !self.market_matches(frame.market(), frame.instrument_id()) {
                    return Ok(0);
                }
                if self.print_is_book(frame.instrument_id().as_str()) {
                    let quote = normalize_overseas_trade_top(
                        frame.as_ref(),
                        &self.overseas_venue,
                        now_ns,
                        self.config.quote_sla_ns,
                    );
                    self.take_book(
                        quote,
                        frame.instrument_id(),
                        frame.market(),
                        None,
                        frame.pit().occurred_at_ns(),
                        OVERSEAS_TRADE_TR_ID,
                        now_ns,
                    );
                }
                // `price_scale` is the frame's own `ZDIV`, never a constant: a
                // venue quoting two decimals and one quoting four must not
                // share a scale.
                let trade = match Trade::new(
                    frame.instrument_id().clone(),
                    frame.market(),
                    frame.price(),
                    frame.trade_volume(),
                    frame.pit().occurred_at_ns(),
                ) {
                    Ok(trade) => trade,
                    Err(err) => return Ok(self.trade_error(&err)),
                };
                self.feed_alive(OVERSEAS_TRADE_TR_ID, trade.occurred_at_ns(), now_ns)?;
                // The overseas feed tags its venue `OVERSEAS`, which is the
                // channel, not the exchange. Asking the master for a venue the
                // frame does not carry would refuse every US print, and
                // guessing one would point at another listing — so the lookup
                // spans the provider venues and a ticker two of them give to
                // two securities comes back AMBIGUOUS.
                let Some(trade) = self.canonicalise(trade, None, OVERSEAS_TRADE_TR_ID)? else {
                    return Ok(0);
                };
                self.counters.trades = self.counters.trades.saturating_add(1);
                self.note_print(&trade, now_ns);
                let produced =
                    self.push_trade(&trade, frame.price_scale(), OVERSEAS_TRADE_TR_ID, now_ns)?;
                // SB-64: the side from the feed's cumulative buy/sell volumes, its 체결강도.
                if frame.trade_volume().scale() == 0 {
                    use stock_provider::kis::fields::{OVERSEAS_TRADE_FIELDS, index_of};
                    let field =
                        |name: &str| frame.raw().get(index_of(&OVERSEAS_TRADE_FIELDS, name));
                    let int =
                        |name: &str| field(name).and_then(|text| crate::flow::decimal_raw(text, 0));
                    let volume = frame.trade_volume().raw();
                    let buy = self.flow_seconds.us_side(
                        trade.instrument_id().as_str(),
                        int("BIVL"),
                        int("ASVL"),
                        volume,
                    );
                    let pit = frame.pit();
                    self.large_prints.observe(
                        trade.instrument_id().as_str(),
                        trade.market(),
                        crate::flow::SIDE_BIVL_ASVL_DELTA,
                        crate::large_prints::Print {
                            occurred_at_ns: trade.occurred_at_ns(),
                            price_raw: frame.price().raw(),
                            price_scale: frame.price().scale(),
                            qty: volume,
                            buy,
                            available_at_ns: pit.available_at_ns(),
                            ingested_at_ns: pit.ingested_at_ns(),
                        },
                        now_ns,
                    );
                    self.flow_seconds.observe(
                        trade.instrument_id().as_str(),
                        trade.market(),
                        crate::flow::SIDE_BIVL_ASVL_DELTA,
                        crate::flow::FlowPrint {
                            occurred_at_ns: trade.occurred_at_ns(),
                            volume,
                            buy,
                            cttr: field("STRN").and_then(|text| crate::flow::decimal_raw(text, 2)),
                            available_at_ns: pit.available_at_ns(),
                            ingested_at_ns: pit.ingested_at_ns(),
                        },
                        now_ns,
                    );
                }
                Ok(produced)
            }
            KisRecord::NxtTrade(_) => {
                self.counters.nxt_prints_unaggregated =
                    self.counters.nxt_prints_unaggregated.saturating_add(1);
                Ok(0)
            }
            KisRecord::Quote(frame) => {
                if !self.market_matches(frame.market(), frame.instrument_id()) {
                    return Ok(0);
                }
                let quote = normalize(
                    frame.as_ref(),
                    &self.krx_venue,
                    None,
                    0,
                    now_ns,
                    self.config.quote_sla_ns,
                );
                self.take_book(
                    quote,
                    frame.instrument_id(),
                    frame.market(),
                    Some(SymbolVenue::Krx),
                    frame.pit().occurred_at_ns(),
                    QUOTE_TR_ID,
                    now_ns,
                );
                Ok(0)
            }
            KisRecord::OverseasQuote(frame) => {
                if !self.market_matches(frame.market(), frame.instrument_id()) {
                    return Ok(0);
                }
                let quote = normalize_overseas(
                    frame.as_ref(),
                    &self.overseas_venue,
                    None,
                    0,
                    now_ns,
                    self.config.quote_sla_ns,
                );
                // Venue lookup as for the overseas trades: the frame names the
                // channel, not the exchange.
                self.take_book(
                    quote,
                    frame.instrument_id(),
                    frame.market(),
                    None,
                    frame.pit().occurred_at_ns(),
                    OVERSEAS_QUOTE_TR_ID,
                    now_ns,
                );
                Ok(0)
            }
        }
    }

    /// One normalized book (KRX or US level 1): counted, held as the
    /// instrument's latest book, and — when the collector persists books —
    /// handed to its open quote second. A refused book is counted and logged.
    #[allow(clippy::too_many_arguments)]
    fn take_book(
        &mut self,
        quote: Result<CanonicalQuote, stock_provider::error::ProviderError>,
        instrument_id: &InstrumentId,
        market: MarketId,
        venue: Option<SymbolVenue>,
        occurred_at_ns: i64,
        tr_id: &'static str,
        now_ns: i64,
    ) {
        match quote {
            Ok(quote) => {
                let Some(instrument) =
                    self.resolve_instrument(instrument_id, venue, occurred_at_ns, tr_id)
                else {
                    return;
                };
                self.counters.quotes = self.counters.quotes.saturating_add(1);
                self.count_book_condition(quote.quality().kind());
                if self.config.persist_quotes {
                    self.hold_quote_second(&instrument, market, &quote, now_ns);
                }
                if instrument.as_str() != instrument_id.as_str() {
                    self.quote_keys.insert(
                        instrument_id.as_str().to_string(),
                        instrument.as_str().to_string(),
                    );
                }
                self.quotes.insert(instrument.as_str().to_string(), quote);
            }
            Err(err) => {
                self.counters.quotes_rejected = self.counters.quotes_rejected.saturating_add(1);
                tracing::warn!(
                    code = StreamError::from(err).code(),
                    instrument = %instrument_id,
                    tr_id,
                    "book snapshot refused"
                );
            }
        }
    }

    /// A record from another market would be bucketed against this session's
    /// calendar and timezone, so it is refused rather than mis-stamped.
    fn market_matches(&mut self, market: MarketId, instrument_id: &InstrumentId) -> bool {
        if market == self.config.session.market() {
            return true;
        }
        self.counters.market_mismatch = self.counters.market_mismatch.saturating_add(1);
        tracing::warn!(
            instrument = %instrument_id,
            record_market = market.code(),
            session_market = self.config.session.market().code(),
            "record belongs to another market"
        );
        false
    }

    /// Counts the book conditions that leave no usable quote. They are quality
    /// events, not errors: the book really was published that way, and a
    /// persisted one is written with its condition (`quotes` module doc).
    fn count_book_condition(&mut self, kind: QuoteQualityKind) {
        let counter = match kind {
            QuoteQualityKind::Crossed => &mut self.counters.quotes_crossed,
            QuoteQualityKind::OneSided => &mut self.counters.quotes_one_sided,
            QuoteQualityKind::Empty => &mut self.counters.quotes_empty,
            QuoteQualityKind::Normal | QuoteQualityKind::Locked | QuoteQualityKind::Stale => {
                return;
            }
        };
        *counter = counter.saturating_add(1);
    }

    /// Hands one normalized book to its instrument's open quote second.
    ///
    /// A book from another market would be filed under this session's market
    /// and date, so it is refused as a print is. A book that cannot be a row is
    /// one second without a row, counted, not a dead writer.
    fn hold_quote_second(
        &mut self,
        instrument: &InstrumentId,
        market: MarketId,
        quote: &CanonicalQuote,
        now_ns: i64,
    ) {
        if !self.market_matches(market, instrument) {
            return;
        }
        let row = match QuoteRow::from_quote(instrument.as_str(), market, quote) {
            Ok(row) => row,
            Err(err) => {
                self.counters.quote_row_errors = self.counters.quote_row_errors.saturating_add(1);
                tracing::error!(code = err.code(), "{err}");
                return;
            }
        };
        match self.quote_seconds.observe(row, now_ns) {
            Observed::Held => {}
            Observed::Closed => {
                self.counters.quote_rows_closed = self.counters.quote_rows_closed.saturating_add(1);
            }
            Observed::Late => {
                self.counters.quotes_late = self.counters.quotes_late.saturating_add(1);
                tracing::warn!(
                    instrument = %instrument,
                    occurred_at_ns = quote.pit().occurred_at_ns(),
                    "a book arrived for a second that already closed; not written"
                );
            }
        }
    }

    /// Rewrites a print instrument id through the symbol master.
    ///
    /// `Ok(None)` means the master could not attribute the print. That is a
    /// **verdict**, not a failure: the counter records it and the second simply
    /// has no bar, which is the honest answer. Without a resolver the trade is
    /// returned untouched and the pipeline stays on the raw-symbol scheme.
    fn canonicalise(
        &mut self,
        trade: Trade,
        venue: Option<SymbolVenue>,
        tr_id: &'static str,
    ) -> Result<Option<Trade>, StreamError> {
        if self.config.resolver.is_none() {
            return Ok(Some(trade));
        }
        let Some(instrument) =
            self.resolve_instrument(trade.instrument_id(), venue, trade.occurred_at_ns(), tr_id)
        else {
            return Ok(None);
        };
        Ok(Some(Trade::new(
            instrument,
            trade.market(),
            trade.price(),
            trade.size(),
            trade.occurred_at_ns(),
        )?))
    }

    /// The id to key this record by: the raw provider symbol when no resolver
    /// is configured, the canonical id when one is, and `None` with a counter
    /// when the master will not attribute it.
    fn resolve_instrument(
        &mut self,
        raw: &InstrumentId,
        venue: Option<SymbolVenue>,
        occurred_at_ns: i64,
        tr_id: &'static str,
    ) -> Option<InstrumentId> {
        // The resolver is cloned out first so the counters stay mutable: an
        // `Arc` clone is a refcount bump, and holding a borrow of `self.config`
        // across the counter update would not compile.
        let Some(resolver) = self.config.resolver.clone() else {
            return Some(raw.clone());
        };
        let query = ResolveQuery {
            provider_id: &self.config.provider_id,
            venue,
            symbol: raw.as_str(),
            at_ns: occurred_at_ns,
        };
        match resolver.resolve(&query) {
            Resolution::Resolved { instrument, .. } => Some(instrument.into_instrument_id()),
            verdict @ Resolution::Ambiguous(_) => {
                self.counters.ambiguous = self.counters.ambiguous.saturating_add(1);
                tracing::error!(
                    tr_id,
                    symbol = raw.as_str(),
                    verdict = verdict.code(),
                    "{}",
                    verdict.reason(&query)
                );
                None
            }
            verdict @ Resolution::Unknown => {
                self.counters.unresolved = self.counters.unresolved.saturating_add(1);
                tracing::warn!(
                    tr_id,
                    symbol = raw.as_str(),
                    verdict = verdict.code(),
                    "{}",
                    verdict.reason(&query)
                );
                None
            }
        }
    }

    /// A valid print on `tr_id` at the market instant `event_ns` proves that
    /// feed alive then for every instrument it carries, not only the one that
    /// printed (module doc, "Which bars are written"). Called before the print
    /// is attributed: a print the symbol master cannot place still came down
    /// the feed. An aggregator not yet created has no seconds to cover.
    fn feed_alive(
        &mut self,
        tr_id: &'static str,
        event_ns: i64,
        now_ns: i64,
    ) -> Result<(), StreamError> {
        let alive = self.tr_alive.entry(tr_id).or_insert(event_ns);
        *alive = (*alive).max(event_ns);
        for entry in self
            .aggregators
            .values_mut()
            .filter(|entry| entry.tr_id == tr_id)
        {
            entry.aggregator.heartbeat(event_ns, now_ns)?;
        }
        Ok(())
    }

    /// Keeps the newest print per instrument (an older one arriving late
    /// does not replace it).
    fn note_print(&mut self, trade: &Trade, now_ns: i64) {
        let price = trade.price();
        let print = LastPrint {
            price: price.raw(),
            price_scale: price.scale(),
            occurred_at_ns: trade.occurred_at_ns(),
            received_ns: now_ns,
        };
        let key = trade.instrument_id().as_str();
        match self.prints.get_mut(key) {
            Some(held) if held.occurred_at_ns > print.occurred_at_ns => {}
            Some(held) => *held = print,
            None => {
                self.prints.insert(key.to_string(), print);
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
            self.aggregators.insert(
                instrument.clone(),
                InstrumentAggregator { aggregator, tr_id },
            );
        }
        let Some(entry) = self.aggregators.get_mut(&instrument) else {
            return Err(StreamError::BarRow {
                reason: format!("aggregator for {instrument} vanished between insert and use"),
            });
        };
        let events = entry.aggregator.push(trade, now_ns)?;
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
            observed_at_ns: now_ns,
            tr_id,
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

        let mut groups: BTreeMap<String, (Vec<BarRow>, BTreeSet<&'static str>)> = BTreeMap::new();
        for entry in pending {
            let row = match BarRow::from_bar(&entry.bar, entry.observed_at_ns) {
                Ok(row) => row,
                Err(err) => {
                    // One unrepresentable bar is a gap of one second; aborting
                    // the run would be a gap of the rest of the day.
                    self.counters.bar_errors = self.counters.bar_errors.saturating_add(1);
                    tracing::error!(code = err.code(), "{err}");
                    continue;
                }
            };
            let domain_path = bars_partition_bucketed(
                entry.bar.market(),
                entry.bar.tf(),
                self.config.session.date_iso(),
                &row.instrument_id,
                self.config.bucket_count,
            )?;
            let partition = layout::from_domain_partition(BARS_DATASET, &domain_path)?;
            let group = groups.entry(partition).or_default();
            group.0.push(row);
            group.1.insert(entry.tr_id);
        }

        let mut units = Vec::with_capacity(groups.len());
        // Which id spelling these rows hold. A generation that does not say is
        // one a later reader has to guess about, and the two schemes must never
        // be mixed inside one (GPT-PROPOSAL-0003 §1).
        let id_scheme = stock_symbol::id_scheme_marker(self.config.id_scheme().code());
        for (partition, (mut rows, feeds)) in groups {
            rows.sort_by_key(BarRow::key);
            let mut source_revisions: Vec<String> = feeds
                .into_iter()
                .map(|tr| {
                    format!(
                        "{SOURCE_ID}:{tr}:{date}",
                        date = self.config.session.date_iso()
                    )
                })
                .collect();
            source_revisions.push(id_scheme.clone());
            source_revisions.sort();
            units.push(CommitUnit {
                partition,
                rows,
                source_revisions,
            });
        }
        Ok(units)
    }

    /// Records a successful commit in the counters.
    pub fn record_commit(&mut self, rows: usize) {
        self.counters.rows_committed = self.counters.rows_committed.saturating_add(rows as u64);
        self.counters.generations_committed = self.counters.generations_committed.saturating_add(1);
    }

    /// The session's large prints as commit units (`crate::large_prints`, DESK-1018 §5.2), on
    /// the flow's batch rule.
    pub fn take_ready_large(
        &mut self,
        now_ns: i64,
        force: bool,
    ) -> Result<Vec<crate::large_prints::LargePrintCommitUnit>, StreamError> {
        let now_ns = self.monotonic(now_ns);
        let pending = self.large_prints.pending();
        if pending == 0 {
            return Ok(Vec::new());
        }
        let aged = self
            .large_prints
            .pending_since_ns()
            .is_some_and(|since| now_ns.saturating_sub(since) >= self.config.batch_interval_ns);
        if !force && !aged && pending < self.config.batch_rows {
            return Ok(Vec::new());
        }
        let trade_tr = match self.config.session.market() {
            MarketId::Kr => TRADE_TR_ID,
            MarketId::Us => OVERSEAS_TRADE_TR_ID,
        };
        crate::large_prints::large_print_commit_units(
            self.large_prints.take(),
            &self.config.session,
            self.config.bucket_count,
            self.config.id_scheme(),
            trade_tr,
        )
    }

    /// The closed per-second trade-flow rows as commit units (`crate::flow`, SB-64), on the
    /// quotes' close and batch rules.
    pub fn take_ready_flow(
        &mut self,
        now_ns: i64,
        force: bool,
    ) -> Result<Vec<crate::flow::FlowCommitUnit>, StreamError> {
        let now_ns = self.monotonic(now_ns);
        self.flow_seconds
            .close_due(now_ns, self.config.quote_sla_ns, force);
        let pending = self.flow_seconds.pending();
        if pending == 0 {
            return Ok(Vec::new());
        }
        let aged = self
            .flow_seconds
            .pending_since_ns()
            .is_some_and(|since| now_ns.saturating_sub(since) >= self.config.batch_interval_ns);
        if !force && !aged && pending < self.config.batch_rows {
            return Ok(Vec::new());
        }
        let trade_tr = match self.config.session.market() {
            MarketId::Kr => TRADE_TR_ID,
            MarketId::Us => OVERSEAS_TRADE_TR_ID,
        };
        crate::flow::flow_commit_units(
            self.flow_seconds.take(),
            &self.config.session,
            self.config.bucket_count,
            self.config.id_scheme(),
            trade_tr,
        )
    }

    /// Closes the quote seconds that are over and builds the quote commit
    /// units that are due, or an empty vector (`quotes` module doc).
    ///
    /// A second is over when the instrument's next book belongs to a later
    /// one (closed as it arrives), when `now_ns` is past its end by
    /// [`PipelineConfig::quote_sla_ns`], or — with `force` — always: the
    /// shutdown flush. Due is [`Pipeline::take_ready`]'s rule on the closed
    /// rows: [`PipelineConfig::batch_rows`] of them, the oldest older than
    /// [`PipelineConfig::batch_interval_ns`], or `force`. Without
    /// [`PipelineConfig::persist_quotes`] there is never anything to take.
    pub fn take_ready_quotes(
        &mut self,
        now_ns: i64,
        force: bool,
    ) -> Result<Vec<QuoteCommitUnit>, StreamError> {
        let now_ns = self.monotonic(now_ns);
        let closed = self
            .quote_seconds
            .close_due(now_ns, self.config.quote_sla_ns, force);
        self.counters.quote_rows_closed = self
            .counters
            .quote_rows_closed
            .saturating_add(closed as u64);
        let pending = self.quote_seconds.pending();
        if pending == 0 {
            return Ok(Vec::new());
        }
        let aged = self
            .quote_seconds
            .pending_since_ns()
            .is_some_and(|since| now_ns.saturating_sub(since) >= self.config.batch_interval_ns);
        if !force && !aged && pending < self.config.batch_rows {
            return Ok(Vec::new());
        }
        quote_commit_units(
            self.quote_seconds.take(),
            &self.config.session,
            self.config.bucket_count,
            self.config.id_scheme(),
        )
    }

    /// Records a successful quote commit in the counters.
    pub fn record_quote_commit(&mut self, rows: usize) {
        self.counters.quote_rows_committed = self
            .counters
            .quote_rows_committed
            .saturating_add(rows as u64);
        self.counters.quote_generations_committed =
            self.counters.quote_generations_committed.saturating_add(1);
    }
}

/// Longest refusal reason a frame-refusal log line carries. A `FrameShape`
/// error quotes the line, and a batched frame is kilobytes of carets.
const REFUSAL_REASON_MAX: usize = 400;

/// The TR id of a realtime line, read from its header only.
fn frame_tr_id(line: &str) -> &str {
    let mut parts = line.splitn(3, '|');
    match (parts.next(), parts.next()) {
        (Some(_flag), Some(tr)) if !tr.is_empty() && tr.len() <= 16 => tr,
        _ => "<unknown>",
    }
}

/// `text` cut to at most `max` bytes on a character boundary.
fn bounded(text: &str, max: usize) -> std::borrow::Cow<'_, str> {
    if text.len() <= max {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    std::borrow::Cow::Owned(format!("{}...(+{} bytes)", &text[..end], text.len() - end))
}

/// Builds the record batch for one partition, in that partition's schema version.
///
/// `bars.v2` carries the per-row ingest clock and `bars.v1` does not, so the
/// version decides the column list. A v2 commit whose row has no recorded
/// receipt instant is refused: the column is `NOT NULL` and there is nothing
/// truthful to put in it.
fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a BarRow>,
    schema_version: &str,
    timeframe: Timeframe,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let schema = Arc::new(match schema_version {
        BARS_V1 => bars_schema(timeframe),
        BARS_V2 => bars_schema_v2(timeframe),
        other => {
            return Err(StreamError::BarRow {
                reason: format!("{other} is not a bars schema version this writer writes"),
            });
        }
    });
    let mut instrument = Vec::with_capacity(count);
    let mut market = Vec::with_capacity(count);
    let mut ts = Vec::with_capacity(count);
    let mut open = Vec::with_capacity(count);
    let mut high = Vec::with_capacity(count);
    let mut low = Vec::with_capacity(count);
    let mut close = Vec::with_capacity(count);
    let mut price_scale = Vec::with_capacity(count);
    let mut volume = Vec::with_capacity(count);
    let mut turnover = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut quality = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);

    for row in rows {
        instrument.push(row.instrument_id.clone());
        market.push(row.market.clone());
        ts.push(row.ts_ns);
        open.push(row.open);
        high.push(row.high);
        low.push(row.low);
        close.push(row.close);
        price_scale.push(row.price_scale);
        volume.push(row.volume);
        turnover.push(row.turnover);
        available.push(row.pit_available_at_ns);
        quality.push(row.quality.clone());
        source.push(row.source_id.clone());
        revision.push(row.revision);
        if schema_version == BARS_V2 {
            let Some(instant) = row.ingested_at_ns else {
                return Err(StreamError::BarRow {
                    reason: format!(
                        "{} at {} revision {} has no recorded receipt instant, so it cannot \
                         be written as {BARS_V2}",
                        row.instrument_id, row.ts_ns, row.revision
                    ),
                });
            };
            ingested.push(instant);
        }
    }

    let mut columns: Vec<ArrayRef> = vec![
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
    if schema_version == BARS_V2 {
        columns.push(Arc::new(Int64Array::from(ingested)));
    }
    Ok(RecordBatch::try_new(schema, columns)?)
}

/// Decodes a committed batch back into rows.
///
/// The inverse of [`rows_to_batch`], used when a restart seeds the writer from
/// the generation already on disk. A column of the wrong type is an error, not
/// a skipped row: a partially decoded generation would be silently truncated on
/// the next commit.
///
/// Both bar versions decode here. `ingested_at_ns` is read when the batch has
/// the column and left `None` when it does not — that is the whole difference
/// between a `bars.v2` and a `bars.v1` generation, and a `bars.v1` row must not
/// come back carrying a receipt instant nobody wrote.
/// The rows of `batch` whose `instrument_id` is one of `keep` ([`read_committed_bars_of`]).
fn keep_instruments(
    batch: &RecordBatch,
    keep: &BTreeSet<String>,
) -> Result<RecordBatch, StreamError> {
    let ids = batch
        .column_by_name("instrument_id")
        .and_then(|column| column.as_any().downcast_ref::<StringArray>())
        .ok_or_else(|| StreamError::BarRow {
            reason: "committed batch has no Utf8 column \"instrument_id\"".to_string(),
        })?;
    let mask: BooleanArray = ids
        .iter()
        .map(|id| Some(id.is_some_and(|id| keep.contains(id))))
        .collect();
    arrow::compute::filter_record_batch(batch, &mask).map_err(|error| StreamError::BarRow {
        reason: format!("committed batch not cut to its instruments: {error}"),
    })
}

fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<BarRow>, StreamError> {
    fn strings<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a StringArray, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<StringArray>())
            .ok_or_else(|| StreamError::BarRow {
                reason: format!("committed batch has no Utf8 column {name:?}"),
            })
    }
    fn i64s<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a Int64Array, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
            .ok_or_else(|| StreamError::BarRow {
                reason: format!("committed batch has no Int64 column {name:?}"),
            })
    }

    let instrument = strings(batch, "instrument_id")?;
    let market = strings(batch, "market")?;
    let quality = strings(batch, "quality")?;
    let source = strings(batch, "source_id")?;
    let ts = i64s(batch, "ts_ns")?;
    let open = i64s(batch, "open")?;
    let high = i64s(batch, "high")?;
    let low = i64s(batch, "low")?;
    let close = i64s(batch, "close")?;
    let volume = i64s(batch, "volume")?;
    let turnover = i64s(batch, "turnover")?;
    let available = i64s(batch, "pit_available_at_ns")?;
    // Present in `bars.v2` only. `None` here is the version's own statement.
    let ingested = match batch.column_by_name("ingested_at_ns") {
        None => None,
        Some(_) => Some(i64s(batch, "ingested_at_ns")?),
    };
    let price_scale = batch
        .column_by_name("price_scale")
        .and_then(|column| column.as_any().downcast_ref::<UInt8Array>())
        .ok_or_else(|| StreamError::BarRow {
            reason: "committed batch has no UInt8 column \"price_scale\"".to_string(),
        })?;
    let revision = batch
        .column_by_name("revision")
        .and_then(|column| column.as_any().downcast_ref::<UInt32Array>())
        .ok_or_else(|| StreamError::BarRow {
            reason: "committed batch has no UInt32 column \"revision\"".to_string(),
        })?;

    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        rows.push(BarRow {
            instrument_id: instrument.value(index).to_string(),
            market: market.value(index).to_string(),
            ts_ns: ts.value(index),
            open: open.value(index),
            high: high.value(index),
            low: low.value(index),
            close: close.value(index),
            price_scale: price_scale.value(index),
            volume: volume.value(index),
            turnover: (!turnover.is_null(index)).then(|| turnover.value(index)),
            pit_available_at_ns: available.value(index),
            quality: quality.value(index).to_string(),
            source_id: source.value(index).to_string(),
            revision: revision.value(index),
            ingested_at_ns: ingested.map(|column| column.value(index)),
        });
    }
    Ok(rows)
}

/// One committed generation of a bars partition, decoded.
///
/// Everything a consumer needs to say *which* bytes it read: the generation
/// `CURRENT` pointed at, the instant that generation was committed, the schema
/// version it was written under, and the upstream revisions that produced it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedBars {
    /// Generation `CURRENT` named when the partition was opened.
    pub generation: u64,
    /// Instant the generation manifest was committed.
    pub committed_at_ns: i64,
    /// Schema version the files were written under.
    pub schema_version: String,
    /// Upstream provenance recorded in the manifest, in manifest order.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified, in manifest order.
    pub rows: Vec<BarRow>,
    /// `path: reason` of every file that did not verify.
    ///
    /// Reported rather than hidden: the rows are missing either way, and a
    /// consumer that cannot tell a short partition from a complete one will
    /// treat a corrupt file as an absence of trades.
    pub quarantined: Vec<String>,
    /// A `D1` partition is read one bar per instrument and session
    /// (`stock_lake::d1_session`): what that rule dropped. Empty for every
    /// other timeframe and for a partition no session of which carries two
    /// labels.
    pub sessions: SessionReport,
}

/// Reads the committed generation of a bars partition.
///
/// `Ok(None)` means the partition has no `CURRENT` — nothing is committed, so
/// there is no generation and no commit instant to speak of. That is a
/// different answer from an error and from an empty generation, and a caller
/// that collapses the three cannot report which one it hit.
///
/// Unlike [`LakeWriter`]'s own resume path this does **not** refuse a partition
/// with quarantined files: a writer must not commit on top of rows it could not
/// read, while a reader can degrade the capability and say why. The decode is
/// the same [`BarRow`] decode either way.
///
/// # One generation
///
/// The rows and the manifest facts (commit instant, schema version, source
/// revisions) are those of **one** generation: [`read_committed_bars_within`].
pub fn read_committed_bars(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedBars>, StreamError> {
    read_committed_bars_within(root, partition, u64::MAX)
}

/// How many times [`read_committed_bars_within`] reads a partition whose
/// `CURRENT` moved between its manifest read and its file read before it
/// gives up. `[U]` prior: the streaming writer commits a partition at most
/// once per `DEFAULT_BATCH_INTERVAL_NS` (5 s), and one read takes a fraction
/// of that, so a second collision in a row is already a writer committing far
/// faster than this platform's own.
const COMMITTED_READ_ATTEMPTS: usize = 3;

/// [`read_committed_bars`], refusing a generation whose manifest records more
/// than `max_rows` rows **before** any file of it is decoded — a caller that
/// holds a generation in memory states its bound here instead of finding out
/// from the allocator.
///
/// `CURRENT` names the generation once per attempt; its manifest is read and
/// its files are read, and the file read (which reads `CURRENT` itself, the
/// lake reader's contract) must land on that same generation. When a writer
/// swapped `CURRENT` in between, the attempt is thrown away and the partition
/// read again — never rows of one generation reported under the commit
/// instant, schema version or provenance of another. After
/// [`COMMITTED_READ_ATTEMPTS`] moving reads it is an error, not a guess.
pub fn read_committed_bars_within(
    root: &Path,
    partition: &str,
    max_rows: u64,
) -> Result<Option<CommittedBars>, StreamError> {
    read_committed_bars_in(root, BARS_DATASET, partition, max_rows)
}

/// [`read_committed_bars_within`] of a partition of another bars-shaped
/// dataset — the REST minute tape (`crate::tape::TAPE_DATASET`) has the
/// `bars` columns in a dataset of its own.
pub fn read_committed_bars_in(
    root: &Path,
    dataset: &str,
    partition: &str,
    max_rows: u64,
) -> Result<Option<CommittedBars>, StreamError> {
    read_committed_bars_as_of(root, dataset, partition, max_rows, None)
}

/// [`read_committed_bars_in`] read **as of** an instant: a `D1` partition of
/// [`BARS_DATASET`] comes back one bar per instrument and session
/// (`stock_lake::d1_session`), its split sessions resolved from what was known
/// at `as_of` (`None` = every committed row, the view of a reader without an
/// instant). Every other partition is read whole, as before.
pub fn read_committed_bars_as_of(
    root: &Path,
    dataset: &str,
    partition: &str,
    max_rows: u64,
    as_of: Option<i64>,
) -> Result<Option<CommittedBars>, StreamError> {
    read_committed_bars_keeping(root, dataset, partition, max_rows, as_of, None)
}

/// [`read_committed_bars`] keeping only the rows of `instruments`: the generation is read and
/// verified whole, as there, and its batches are cut to those instruments **before** the `D1`
/// rule and the row decode — a reader of one or two instruments (the desk's plan) decoded every
/// row of the market's month into [`BarRow`]s to keep a few (2026-10-22: 5.9 s a US symbol over
/// 26 months, 148 k rows a month). The rule is per instrument and session (`d1_session`), so the
/// kept instruments' bars are the ones the whole read gives; [`CommittedBars::sessions`] reports
/// the kept rows only.
pub fn read_committed_bars_of(
    root: &Path,
    partition: &str,
    instruments: &BTreeSet<String>,
) -> Result<Option<CommittedBars>, StreamError> {
    read_committed_bars_keeping(
        root,
        BARS_DATASET,
        partition,
        u64::MAX,
        None,
        Some(instruments),
    )
}

/// [`read_committed_bars_in`] of **one** instrument of a partition that is not a `D1` one — the
/// generation's files read through `stock_lake::reader::read_files_where`: every file verified as
/// the whole read verifies it (the sha256 of the whole file, its row count against its own
/// metadata), a row group and a page decoded only when its `instrument_id` statistics can hold the
/// instrument and its rows then cut to it — before any row is decoded into a [`BarRow`]. A chart of one name no longer
/// decodes every row of the market's minute day (2026-10-27: a cold KR `M5` first page decoded ~12
/// day partitions of ~550 k rows each to keep one name's ~390 a day — 9–16.5 s on the desk; the
/// KR minute files are written sorted by instrument in row groups of
/// `stock_domain::lake::TARGET_ROW_GROUP_ROWS`, so one row group of five is decoded).
///
/// The rest is [`read_committed_bars_in`]'s: one generation — `CURRENT` read once, the manifest
/// it names read once (2026-10-30: it was parsed twice, a `bars` minute day's 1.1–1.6 MB of JSON
/// each time) and exactly that generation's files read; a generation collected before its files
/// were read (a file missing while `CURRENT` moved on) is read again at the new `CURRENT`, up to
/// [`COMMITTED_READ_ATTEMPTS`] times — `max_rows` refused from the manifest before a file is
/// read, the manifest's commit instant, schema version and source revisions. A `D1` partition is
/// refused — its session rule (`d1_session`) reads the whole month.
pub fn read_committed_bars_in_one(
    root: &Path,
    dataset: &str,
    partition: &str,
    max_rows: u64,
    instrument: &str,
) -> Result<Option<CommittedBars>, StreamError> {
    refuse_d1_one(dataset, partition)?;
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    let mut moved = Vec::with_capacity(COMMITTED_READ_ATTEMPTS);
    for _ in 0..COMMITTED_READ_ATTEMPTS {
        let Some((manifest, files)) =
            committed_manifest_within(root, dataset, partition, &partition_dir, max_rows)?
        else {
            return Ok(None);
        };
        let Some((rows, quarantined)) =
            generation_rows_of(root, &partition_dir, &files, instrument, &mut moved)?
        else {
            continue;
        };
        return Ok(Some(CommittedBars {
            generation: files.generation(),
            committed_at_ns: manifest.committed_at_ns(),
            schema_version: manifest.schema_version().to_string(),
            source_revisions: manifest.source_revisions().to_vec(),
            rows,
            quarantined,
            sessions: SessionReport::default(),
        }));
    }
    Err(moved_error(partition, &moved))
}

/// One instrument's rows of one committed generation ([`read_committed_bars_one`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedOne {
    /// The generation read: its files as its manifest lists them, its schema version and commit
    /// instant — what a caller hands back as `known` to read another instrument of it.
    pub files: GenerationFiles,
    /// The instrument's rows of every file that verified, in manifest order.
    pub rows: Vec<BarRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// [`read_committed_bars_in_one`] for a caller that reads one generation for instrument after
/// instrument (the desk's minute chart): `known` = the [`GenerationFiles`] of a generation it read
/// before and that is still the one `CURRENT` names (the caller just read `CURRENT` itself) — its
/// files are read without reading `CURRENT` or the manifest again; without it, as
/// [`read_committed_bars_in_one`] (one `CURRENT`, one manifest, `max_rows` refused before a file is
/// read). Either way a generation collected before its files were read is read again at the new
/// `CURRENT`. The manifest's source revisions are not part of the answer.
pub fn read_committed_bars_one(
    root: &Path,
    dataset: &str,
    partition: &str,
    max_rows: u64,
    instrument: &str,
    known: Option<&GenerationFiles>,
) -> Result<Option<CommittedOne>, StreamError> {
    refuse_d1_one(dataset, partition)?;
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    let mut moved = Vec::with_capacity(COMMITTED_READ_ATTEMPTS);
    let mut known =
        known.filter(|files| files.dataset() == dataset && files.partition() == partition);
    for _ in 0..COMMITTED_READ_ATTEMPTS {
        let files = match known.take() {
            Some(files) => files.clone(),
            None => {
                match committed_manifest_within(root, dataset, partition, &partition_dir, max_rows)?
                {
                    Some((_, files)) => files,
                    None => return Ok(None),
                }
            }
        };
        let Some((rows, quarantined)) =
            generation_rows_of(root, &partition_dir, &files, instrument, &mut moved)?
        else {
            continue;
        };
        return Ok(Some(CommittedOne {
            files,
            rows,
            quarantined,
        }));
    }
    Err(moved_error(partition, &moved))
}

/// A `D1` partition is read whole (its session rule), never one instrument of it.
fn refuse_d1_one(dataset: &str, partition: &str) -> Result<(), StreamError> {
    if dataset == BARS_DATASET && d1_session::is_d1_partition(partition) {
        return Err(StreamError::BarRow {
            reason: format!(
                "{partition}: a D1 partition is read whole (its session rule), not one instrument"
            ),
        });
    }
    Ok(())
}

/// The manifest of the generation `CURRENT` names (read once) and its [`GenerationFiles`] —
/// `None` when nothing is committed; a generation recording more than `max_rows` rows refused.
fn committed_manifest_within(
    root: &Path,
    dataset: &str,
    partition: &str,
    partition_dir: &Path,
    max_rows: u64,
) -> Result<Option<(GenerationManifest, GenerationFiles)>, StreamError> {
    let Some(generation) = layout::read_current(partition_dir)? else {
        return Ok(None);
    };
    let manifest = stock_lake::reader::read_manifest_at(root, dataset, partition, generation)?;
    let recorded = manifest.total_rows();
    if recorded > max_rows {
        return Err(StreamError::BarRow {
            reason: format!(
                "{partition} generation {generation} records {recorded} rows, over the \
                 {max_rows} this reader holds"
            ),
        });
    }
    let files = GenerationFiles::of(&manifest);
    Ok(Some((manifest, files)))
}

/// One instrument's rows of a generation and `path: reason` of each file that did not verify.
type InstrumentRows = (Vec<BarRow>, Vec<String>);

/// `instrument`'s rows of the generation `files` names and the files that did not verify —
/// `None` (the move noted in `moved`) when a file is missing because `CURRENT` moved on and the
/// generation was collected: the caller reads the new one.
fn generation_rows_of(
    root: &Path,
    partition_dir: &Path,
    files: &GenerationFiles,
    instrument: &str,
    moved: &mut Vec<String>,
) -> Result<Option<InstrumentRows>, StreamError> {
    let outcome = read_files_where(
        root,
        files,
        Verify::Sha256,
        StringEq {
            column: "instrument_id",
            value: instrument,
        },
    )?;
    if outcome
        .quarantined
        .iter()
        .any(|file| file.reason == QuarantineReason::Missing)
    {
        let now = layout::read_current(partition_dir)?;
        if now != Some(files.generation()) {
            moved.push(format!(
                "{}->{}",
                files.generation(),
                now.map_or_else(|| "none".to_string(), |g| g.to_string())
            ));
            return Ok(None);
        }
    }
    let quarantined = outcome
        .quarantined
        .iter()
        .map(|file| format!("{}: {}", file.path, file.reason))
        .collect();
    let mut rows = Vec::new();
    for batch in outcome.batches {
        rows.append(&mut batch_to_rows(&batch)?);
    }
    Ok(Some((rows, quarantined)))
}

fn moved_error(partition: &str, moved: &[String]) -> StreamError {
    StreamError::BarRow {
        reason: format!(
            "{partition}: CURRENT moved during each of {COMMITTED_READ_ATTEMPTS} reads ({})",
            moved.join(", ")
        ),
    }
}

fn read_committed_bars_keeping(
    root: &Path,
    dataset: &str,
    partition: &str,
    max_rows: u64,
    as_of: Option<i64>,
    keep: Option<&BTreeSet<String>>,
) -> Result<Option<CommittedBars>, StreamError> {
    let daily = dataset == BARS_DATASET && d1_session::is_d1_partition(partition);
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    let mut moved = Vec::with_capacity(COMMITTED_READ_ATTEMPTS);
    for _ in 0..COMMITTED_READ_ATTEMPTS {
        let Some(generation) = layout::read_current(&partition_dir)? else {
            return Ok(None);
        };
        let manifest = stock_lake::reader::read_manifest_at(root, dataset, partition, generation)?;
        let recorded = manifest.total_rows();
        if recorded > max_rows {
            return Err(StreamError::BarRow {
                reason: format!(
                    "{partition} generation {generation} records {recorded} rows, over the \
                     {max_rows} this reader holds"
                ),
            });
        }
        let mut outcome = read_partition(root, dataset, partition, Verify::Sha256)?;
        if outcome.generation != generation {
            moved.push(format!("{generation}->{}", outcome.generation));
            continue;
        }
        if let Some(keep) = keep {
            outcome.batches = outcome
                .batches
                .into_iter()
                .map(|batch| keep_instruments(&batch, keep))
                .collect::<Result<_, _>>()?;
        }
        let (outcome, sessions) = if daily {
            let read = d1_session::normalize_outcome(root, dataset, partition, outcome, as_of)?;
            (read.outcome, read.sessions)
        } else {
            (outcome, SessionReport::default())
        };
        let quarantined = outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect();
        let mut rows = Vec::new();
        // Each batch is dropped once decoded: the columnar copy and the row
        // copy of the generation never coexist whole.
        for batch in outcome.batches {
            rows.append(&mut batch_to_rows(&batch)?);
        }
        return Ok(Some(CommittedBars {
            generation,
            committed_at_ns: manifest.committed_at_ns(),
            schema_version: manifest.schema_version().to_string(),
            source_revisions: manifest.source_revisions().to_vec(),
            rows,
            quarantined,
            sessions,
        }));
    }
    Err(StreamError::BarRow {
        reason: format!(
            "{partition}: CURRENT moved during each of {COMMITTED_READ_ATTEMPTS} reads ({})",
            moved.join(", ")
        ),
    })
}

/// [`read_committed_bars_in`] of one given `generation` of a partition that
/// is not a `D1` one — an earlier generation than `CURRENT`, as it was
/// committed (`stock_lake::reader::read_generation`): what a reader as of an
/// earlier instant reads. `None` when that generation's manifest is not there
/// (never written, or its data collected); its files are verified as the
/// current ones are, a missing or corrupt one quarantined.
pub fn read_generation_bars_within(
    root: &Path,
    dataset: &str,
    partition: &str,
    generation: u64,
    max_rows: u64,
) -> Result<Option<CommittedBars>, StreamError> {
    if dataset == BARS_DATASET && d1_session::is_d1_partition(partition) {
        return Err(StreamError::BarRow {
            reason: format!(
                "{partition}: a D1 partition is read as of an instant \
                 (read_committed_bars_as_of), not by generation"
            ),
        });
    }
    let manifest = match stock_lake::reader::read_manifest_at(root, dataset, partition, generation)
    {
        Ok(manifest) => manifest,
        Err(stock_lake::LakeError::ManifestMissing { .. }) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let recorded = manifest.total_rows();
    if recorded > max_rows {
        return Err(StreamError::BarRow {
            reason: format!(
                "{partition} generation {generation} records {recorded} rows, over the \
                 {max_rows} this reader holds"
            ),
        });
    }
    let outcome =
        stock_lake::reader::read_generation(root, dataset, partition, generation, Verify::Sha256)?;
    let quarantined = outcome
        .quarantined
        .iter()
        .map(|file| format!("{}: {}", file.path, file.reason))
        .collect();
    let mut rows = Vec::new();
    for batch in outcome.batches {
        rows.append(&mut batch_to_rows(&batch)?);
    }
    Ok(Some(CommittedBars {
        generation,
        committed_at_ns: manifest.committed_at_ns(),
        schema_version: manifest.schema_version().to_string(),
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined,
        sessions: SessionReport::default(),
    }))
}

/// [`read_committed_bars_as_of`] of one given earlier `generation` of a `D1`
/// partition of [`BARS_DATASET`] rather than the one `CURRENT` names: what a
/// reader as of an instant before a later commit reads (`stock-host`
/// `lake_daily.rs`, the readiness probe's history). Its split sessions are
/// resolved from what was known at `as_of`, as the current generation's are.
/// `None` when that generation's manifest is not there (never written, or
/// collected); its files are verified as the current ones are, and a missing
/// or corrupt one comes back quarantined, never as an empty success.
pub fn read_d1_generation_bars_as_of(
    root: &Path,
    partition: &str,
    generation: u64,
    max_rows: u64,
    as_of: Option<i64>,
) -> Result<Option<CommittedBars>, StreamError> {
    if !d1_session::is_d1_partition(partition) {
        return Err(StreamError::BarRow {
            reason: format!("{partition} is not a D1 partition"),
        });
    }
    let manifest =
        match stock_lake::reader::read_manifest_at(root, BARS_DATASET, partition, generation) {
            Ok(manifest) => manifest,
            Err(stock_lake::LakeError::ManifestMissing { .. }) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
    let recorded = manifest.total_rows();
    if recorded > max_rows {
        return Err(StreamError::BarRow {
            reason: format!(
                "{partition} generation {generation} records {recorded} rows, over the \
                 {max_rows} this reader holds"
            ),
        });
    }
    let outcome = stock_lake::reader::read_generation(
        root,
        BARS_DATASET,
        partition,
        generation,
        Verify::Sha256,
    )?;
    let read = d1_session::normalize_outcome(root, BARS_DATASET, partition, outcome, as_of)?;
    let quarantined = read
        .outcome
        .quarantined
        .iter()
        .map(|file| format!("{}: {}", file.path, file.reason))
        .collect();
    let mut rows = Vec::new();
    for batch in read.outcome.batches {
        rows.append(&mut batch_to_rows(&batch)?);
    }
    Ok(Some(CommittedBars {
        generation,
        committed_at_ns: manifest.committed_at_ns(),
        schema_version: manifest.schema_version().to_string(),
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined,
        sessions: read.sessions,
    }))
}

/// What the writer knows about one partition.
#[derive(Debug, Default)]
struct PartitionState {
    generation: u64,
    rows: BTreeMap<(String, i64, u32), BarRow>,
    source_revisions: BTreeSet<String>,
    /// `id-scheme:` value of the generation this state was seeded from, when
    /// the committed generation declared one.
    committed_id_scheme: Option<String>,
    /// Schema version every generation of this partition is written under.
    ///
    /// Read from the committed manifest when the partition already exists, so a
    /// `bars.v1` partition keeps being `bars.v1`: upgrading it in place would
    /// mean rewriting rows whose receipt instant was never recorded. Only a
    /// partition this writer creates takes the writer's own preference.
    schema_version: String,
}

impl PartitionState {
    /// Highest revision held for one bar, if any.
    fn top_revision(&self, instrument_id: &str, ts_ns: i64) -> Option<u32> {
        self.rows
            .range(
                (instrument_id.to_string(), ts_ns, 0)
                    ..=(instrument_id.to_string(), ts_ns, u32::MAX),
            )
            .map(|((_, _, revision), _)| *revision)
            .next_back()
    }
}

/// Commits [`CommitUnit`]s, holding each partition's full session content.
///
/// A lake generation is a **snapshot**: the reader sees exactly the files the
/// committed manifest names. Writing only the newest bars would make every
/// commit delete the previous ones, so the writer merges instead — seeded from
/// the committed generation the first time a partition is touched, which is
/// what makes a restart indistinguishable from an uninterrupted run.
///
/// The generation number is the lake's compare-and-swap guard: it is read from
/// `CURRENT` on that first touch and carried forward from each returned
/// manifest afterwards, so a restart re-reads rather than assuming.
///
/// **A published `(instrument, ts, revision)` is closed.** A restart that
/// re-derives the same second from a partial replay would otherwise overwrite a
/// complete bar with an incomplete one; instead an identical re-derivation is a
/// no-op and a differing one is appended as the next revision, which is exactly
/// the late-tick rule of `IMP-50-DATA.md` §9. Compaction resolves a bar to its
/// highest revision, so the reader still sees one.
///
/// This is synchronous `std::fs` on purpose — the lake commit is fsync-bound
/// and has no async form; the caller keeps it off the reactor thread.
#[derive(Debug)]
pub struct LakeWriter {
    root: PathBuf,
    writer_id: String,
    /// Dataset below the root: [`BARS_DATASET`], or the REST minute tape's.
    dataset: &'static str,
    /// Timeframe the rows are, stated in every file's schema metadata.
    timeframe: Timeframe,
    partitions: BTreeMap<String, PartitionState>,
    promotions: u64,
    /// Schema version for partitions this writer creates. Existing partitions
    /// keep the version of their committed generation, whatever this says.
    new_partition_schema: &'static str,
}

impl LakeWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    ///
    /// New partitions are written as [`BARS_V2`], so every row this pipeline
    /// commits carries the instant it was received and a replay can reproduce
    /// delivery (`STRATEGY.md` section 3-6 `DELIVERY_REPLAY`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> LakeWriter {
        LakeWriter::with_new_partition_schema(root, writer_id, BARS_V2)
    }

    /// A writer whose **new** partitions are [`BARS_V1`] — without the per-row
    /// ingest clock.
    ///
    /// Two callers need this and neither is the streaming process: the golden
    /// that proves a `bars.v1` partition still refuses a row ingest clock, and a
    /// rollback in which a reader that predates the column has to keep being
    /// fed. Partitions that already exist are unaffected either way.
    pub fn without_row_ingest_clock(
        root: impl Into<PathBuf>,
        writer_id: impl Into<String>,
    ) -> LakeWriter {
        LakeWriter::with_new_partition_schema(root, writer_id, BARS_V1)
    }

    fn with_new_partition_schema(
        root: impl Into<PathBuf>,
        writer_id: impl Into<String>,
        new_partition_schema: &'static str,
    ) -> LakeWriter {
        LakeWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            dataset: BARS_DATASET,
            timeframe: Timeframe::S1,
            partitions: BTreeMap::new(),
            promotions: 0,
            new_partition_schema,
        }
    }

    /// A writer of `timeframe` rows into `dataset` — the same snapshot,
    /// closed-revision and id-scheme rules, another dataset. New partitions are
    /// [`BARS_V2`]. The REST minute tape (`crate::tape`) is the one caller: its
    /// rows are `M1` and live in a dataset of their own, so they can never
    /// merge into — or be merged by — the provider minute backfill of
    /// `bars/…/tf=M1`.
    pub fn for_dataset(
        root: impl Into<PathBuf>,
        writer_id: impl Into<String>,
        dataset: &'static str,
        timeframe: Timeframe,
    ) -> LakeWriter {
        LakeWriter {
            dataset,
            timeframe,
            ..LakeWriter::new(root, writer_id)
        }
    }

    /// How often a re-derived bar was appended as a new revision instead of
    /// overwriting a published one. Non-zero after a restart means the replay
    /// disagreed with what was already committed.
    pub const fn promotions(&self) -> u64 {
        self.promotions
    }

    /// Lake root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Dataset written.
    pub const fn dataset(&self) -> &'static str {
        self.dataset
    }

    /// Rows this writer currently holds for a partition.
    pub fn rows_held(&self, partition: &str) -> usize {
        self.partitions
            .get(partition)
            .map_or(0, |state| state.rows.len())
    }

    /// Merges a unit into its partition and commits the whole partition.
    pub fn commit(&mut self, unit: &CommitUnit) -> Result<GenerationManifest, StreamError> {
        self.load(&unit.partition)?;
        self.check_id_scheme(unit)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::BarRow {
                reason: format!("partition {} vanished after load", unit.partition),
            });
        };
        let mut promotions = 0_u64;
        for row in &unit.rows {
            match state.rows.get(&row.key()) {
                // Nothing published under this identity yet.
                None => {
                    state.rows.insert(row.key(), row.clone());
                }
                // The same bar again, byte for byte apart from when we learned
                // it: a retry, or a restart that re-derived what is already
                // there. Idempotent.
                Some(existing) if existing.same_bar(row) => {}
                // A different bar is claiming a revision that is already
                // published. A published revision is closed — decisions may
                // have read it — so the correction is appended as the next
                // revision instead of overwriting it (`IMP-50-DATA.md` §9).
                Some(_) => {
                    let next = state
                        .top_revision(&row.instrument_id, row.ts_ns)
                        .map_or(row.revision, |top| top.saturating_add(1));
                    let mut promoted = row.clone();
                    promoted.revision = next;
                    tracing::warn!(
                        instrument = %row.instrument_id,
                        ts_ns = row.ts_ns,
                        claimed_revision = row.revision,
                        stored_revision = next,
                        "a committed revision was re-derived differently; appended as a revision"
                    );
                    promotions += 1;
                    state.rows.insert(promoted.key(), promoted);
                }
            }
        }
        self.promotions = self.promotions.saturating_add(promotions);
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::BarRow {
                reason: format!("partition {} vanished mid-merge", unit.partition),
            });
        };
        for revision in &unit.source_revisions {
            state.source_revisions.insert(revision.clone());
        }

        let schema_version = state.schema_version.clone();
        let batch = rows_to_batch(state.rows.values(), &schema_version, self.timeframe)?;
        let batches = [batch];
        let revisions: Vec<String> = state.source_revisions.iter().cloned().collect();
        let manifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: self.dataset,
            partition: &unit.partition,
            batches: &batches,
            schema_version: &schema_version,
            key_columns: &BARS_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            // Default row-group cadence: one heartbeat per HEARTBEAT_ROWS rows.
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        tracing::info!(
            partition = %unit.partition,
            generation = manifest.generation(),
            schema_version = %schema_version,
            new_rows = unit.rows.len(),
            total_rows = state.rows.len(),
            dataset = self.dataset,
            timeframe = self.timeframe.code(),
            "bars committed"
        );
        Ok(manifest)
    }

    /// Refuses a merge that would put two id spellings in one generation.
    ///
    /// The writer's whole job is to merge the committed rows with the session's,
    /// so this has to run **before** the merge: afterwards the two are one map
    /// and the mixture is already made.
    fn check_id_scheme(&self, unit: &CommitUnit) -> Result<(), StreamError> {
        let Some(state) = self.partitions.get(&unit.partition) else {
            return Ok(());
        };
        check_id_scheme(
            &unit.partition,
            state.generation,
            state.committed_id_scheme.as_deref(),
            &unit.source_revisions,
        )
    }

    /// Seeds a partition from the committed generation, once.
    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let partition_dir = layout::partition_dir(&self.root, self.dataset, partition)?;
        let mut state = PartitionState {
            schema_version: self.new_partition_schema.to_string(),
            ..PartitionState::default()
        };
        if let Some(generation) = layout::read_current(&partition_dir)? {
            let outcome = read_partition(&self.root, self.dataset, partition, Verify::Sha256)?;
            if !outcome.quarantined.is_empty() {
                // Committing on top of a partially readable generation would
                // silently drop the rows we could not read.
                return Err(StreamError::BarRow {
                    reason: format!(
                        "partition {partition} generation {generation} has {} unreadable file(s); \
                         recover it before streaming into it",
                        outcome.quarantined.len()
                    ),
                });
            }
            for batch in &outcome.batches {
                for row in batch_to_rows(batch)? {
                    state.rows.insert(row.key(), row);
                }
            }
            let manifest = stock_lake::reader::read_manifest_at(
                &self.root,
                self.dataset,
                partition,
                generation,
            )?;
            for revision in manifest.source_revisions() {
                state.source_revisions.insert(revision.clone());
            }
            // A committed generation with no marker predates the canonical path
            // and therefore holds raw provider symbols; that is a fact about the
            // bytes, not a default being filled in. A generation that already
            // declares two is reported by `check_id_scheme`.
            state.committed_id_scheme = Some(
                id_scheme_of(manifest.source_revisions())
                    .unwrap_or_else(Some)
                    .unwrap_or_else(|| IdScheme::Raw.code().to_string()),
            );
            // The partition's own version wins over this writer's preference: a
            // generation is a snapshot, and writing v2 on top of rows decoded
            // from v1 would need a receipt instant those rows never carried.
            if !matches!(manifest.schema_version(), BARS_V1 | BARS_V2) {
                return Err(StreamError::BarRow {
                    reason: format!(
                        "partition {partition} generation {generation} is {}, which this writer \
                         does not write",
                        manifest.schema_version()
                    ),
                });
            }
            state.schema_version = manifest.schema_version().to_string();
            state.generation = generation;
            tracing::info!(
                partition = %partition,
                generation,
                schema_version = manifest.schema_version(),
                rows = state.rows.len(),
                "resumed a committed partition"
            );
        }
        self.partitions.insert(partition.to_string(), state);
        Ok(())
    }
}
