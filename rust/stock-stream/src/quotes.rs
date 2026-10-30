//! End-of-second books in the lake — the `quotes` dataset (`quotes.v2`).
//!
//! ```text
//!  H0STASP0 ─▶ quote::normalize ─┬─▶ latest book (memory, Pipeline::latest_quote)
//!                                └─▶ QuoteSeconds: one open second per instrument
//!                                          │ closes
//!                                          ▼
//!             QuoteCommitUnit ─▶ QuoteWriter ─▶ stock_lake::commit_partition_recovering
//!                  lake/canonical/quotes/market=KR/tf=S1/date=…/bucket=NN
//! ```
//!
//! A US session feeds the same path from `HDFSASP0` (level 1, one level a
//! side, `quote::normalize_overseas`) into `market=US`, priced at the frame's
//! own `zdiv` (the row's `price_scale`); its provenance names that TR.
//!
//! # Why the book is persisted
//!
//! The runtime process reads the lake, not this process's memory. Without a
//! committed book it has no quote, and its planner refuses every Shadow entry
//! `DATA_NOT_READY` ("quote absent"). This module makes the book the collector
//! already normalizes durable, at the grain the bars have: one second.
//!
//! # One row per instrument per second with a book
//!
//! The row of second `S` is the top of the **last** book received whose own
//! event time falls in `S` — the book at the end of that second — and, since
//! `quotes.v2` (STR-25 (C), 2026-10-03), the sums of the resting sizes of its
//! first [`DEPTH_SUM_LEVELS`] levels on each side (`bid_depth`/`ask_depth`, a
//! padded slot counting 0): the order-book imbalance of that book is
//! `stock_data::order_book::obi_from_depth` of the two. A book that does not
//! publish that many levels (a US level-one book) has `NULL` depths, never 0.
//! A `quotes.v1` generation reads with `NULL` depths and is rewritten as
//! `quotes.v2` by the next commit to its partition. A second in
//! which the instrument's book was not published writes nothing: KIS publishes
//! a book when it changes, and restating it every second would assert
//! observations nobody made. A quiet book therefore ages in the reader's hands
//! (its `occurred_at_ns` stays where it was), which is the honest reading of
//! "nothing was heard".
//!
//! # When a second closes
//!
//! * the instrument's next book belongs to a later second — the exchange
//!   publishes one instrument's book in time order, so the earlier second is
//!   over;
//! * the pipeline's clock is past the second's end by the quote SLA
//!   (`PipelineConfig::quote_sla_ns`) — a book of that second still in flight
//!   would arrive `STALE`;
//! * a flush (`Pipeline::take_ready_quotes` with `force`, the shutdown).
//!
//! A book for a second that already closed is **late**: counted
//! (`PipelineCounters::quotes_late`) and not written — the closed row may
//! already be committed, and a decision may have read it.
//!
//! # Every book condition is a row
//!
//! `CanonicalQuote` never repairs a book, and neither does this module: a
//! locked, crossed, one-sided or empty book is written with the sides it has
//! (an absent side is `NULL` in both its columns, never a `0` level) and its
//! condition in `quality`. The reader folds a crossed, one-sided or empty book
//! into "no quote". Writing it is what keeps the reader from answering with the
//! book before it — a quote that no longer exists (`stock_provider::quote`: the
//! consumer folds `EMPTY` into `MISSING`, never into "the previous quote still
//! holds"). The pipeline also counts these conditions
//! (`PipelineCounters::quotes_crossed` and friends).
//!
//! # Clocks
//!
//! | column | value |
//! |---|---|
//! | `ts_ns` | the second the row closes: `occurred_at_ns` floored to the second |
//! | `occurred_at_ns` | the book's own event time (`BSOP_HOUR`) |
//! | `pit_available_at_ns` | the instant the book reached us — a stream datum is knowable when received |
//! | `ingested_at_ns` | the same receipt instant (the `bars.v2` pair) |
//!
//! The delivery clocks belong to the book the row holds, not to whatever closed
//! the second: the book was knowable from its own receipt, and a reader asking
//! between the two instants must get it.
//!
//! # A generation is a snapshot; a published revision is closed
//!
//! [`QuoteWriter`] applies [`crate::pipeline::LakeWriter`]'s two rules to this
//! dataset. It holds each partition's session rows (seeded from the committed
//! generation on first touch) and rewrites the whole set, so a commit adds rows
//! instead of replacing them and a restart between seconds writes the same
//! bytes as an uninterrupted run. A published `(instrument, second, revision)`
//! is never overwritten: the same book again is a no-op, a different book for
//! that second (a restart inside it) is appended as the next revision.
//!
//! # Layout
//!
//! Below the dataset the partitions are the bars' `S1` partitions — the same
//! `market=<M>/tf=S1/date=<D>/bucket=<NN>` segments from the same bucket rule
//! ([`quotes_partition`]) — so an instrument's book and its bars sit in
//! same-named partitions of two datasets, and a reader opens one directory per
//! instrument.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, Int64Array, Int64Builder, ListArray, ListBuilder, RecordBatch, StringArray,
    UInt8Array, UInt32Array,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::bars_partition_bucketed;
use stock_domain::market::MarketId;
use stock_domain::numeric::MAX_SCALE;
use stock_feed::IdScheme;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{
    GenerationFiles, StringEq, Verify, read_files_where, read_manifest_at, read_partition,
};
use stock_lake::schema::quotes_schema_v3;
// Re-exported: a consumer of a committed generation has to be able to name the
// version it read without depending on the lake crate itself.
pub use stock_lake::schema::{QUOTES_V1, QUOTES_V2, QUOTES_V3};
use stock_provider::kis::frame::{OVERSEAS_QUOTE_TR_ID, QUOTE_TR_ID};
use stock_provider::quote::{CanonicalQuote, Level, QuoteQualityKind};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::pipeline::{BARS_DATASET, SOURCE_ID, check_id_scheme, id_scheme_of};

mod checkpoint;
pub(crate) use checkpoint::QuoteSecondsCheckpoint;

/// Dataset the end-of-second books are committed to.
pub const QUOTES_DATASET: &str = "quotes";

/// Levels of a book's ladder a `quotes.v3` row keeps (the KRX ten-level book).
pub const LADDER_LEVELS: usize = 10;

/// One level of a book's ladder (`quotes.v3`, SB-64): each side's price (raw
/// ticks at the row's `price_scale`) and resting size (an integer count); a side
/// the book left empty at that level is `None` in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LadderLevel {
    /// The bid price at this level.
    pub bid_price: Option<i64>,
    /// The size resting at it.
    pub bid_size: Option<i64>,
    /// The ask price at this level.
    pub ask_price: Option<i64>,
    /// The size resting at it.
    pub ask_size: Option<i64>,
}
/// Commit key: one row per instrument per second, `+1` per appended correction.
pub const QUOTES_COMMIT_KEY: [&str; 3] = ["instrument_id", "ts_ns", "revision"];

const SECOND_NS: i64 = 1_000_000_000;

/// Levels per side summed into `bid_depth`/`ask_depth`: the order-book
/// imbalance's default `K` (`stock_data::order_book::DEFAULT_LEVELS`, the
/// legacy `ObiParams.levels`).
pub const DEPTH_SUM_LEVELS: usize = stock_data::order_book::DEFAULT_LEVELS as usize;

/// The partition of `instrument_id`'s book on `market` for the trading date
/// `date_iso`, below the `quotes` dataset: the bars' `S1` partition of that
/// instrument (module doc, "Layout").
///
/// One function for the writer and every reader. `buckets` is the writer's
/// hash-bucket count ([`crate::pipeline::PipelineConfig::bucket_count`]); a
/// reader built with another count looks in another directory.
pub fn quotes_partition(
    market: MarketId,
    date_iso: &str,
    instrument_id: &str,
    buckets: u16,
) -> Result<String, StreamError> {
    let domain = bars_partition_bucketed(market, Timeframe::S1, date_iso, instrument_id, buckets)?;
    Ok(layout::from_domain_partition(BARS_DATASET, &domain)?)
}

/// One committed book row, in the exact column order of `quotes.v2`.
///
/// A row type rather than an Arrow batch for the reason [`crate::pipeline::BarRow`]
/// is one: the writer merges committed rows with the session's, and a keyed map
/// of rows is what makes a generation a snapshot.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteRow {
    /// Instrument identity, in the pipeline's id scheme.
    pub instrument_id: String,
    /// Market code.
    pub market: String,
    /// Venue that published the book.
    pub venue: String,
    /// The second the row closes: its start, event time.
    pub ts_ns: i64,
    /// The book's own event time.
    pub occurred_at_ns: i64,
    /// Best bid in raw ticks at `price_scale`; `None` when no bid was quoted.
    pub bid_price: Option<i64>,
    /// Size resting at the best bid (an integer count); `None` with the price.
    pub bid_size: Option<i64>,
    /// Best ask in raw ticks at `price_scale`; `None` when no ask was quoted.
    pub ask_price: Option<i64>,
    /// Size resting at the best ask; `None` with the price.
    pub ask_size: Option<i64>,
    /// Decimal places of the prices; `None` exactly when neither side has one.
    pub price_scale: Option<u8>,
    /// Book condition.
    pub quality: QuoteQualityKind,
    /// Instant the book became knowable to us: its receipt.
    pub pit_available_at_ns: i64,
    /// Instant this process received the book.
    pub ingested_at_ns: i64,
    /// Always [`SOURCE_ID`] here.
    pub source_id: String,
    /// `0` on first close, `+1` per correction appended over a published row.
    pub revision: u32,
    /// Sum of the first [`DEPTH_SUM_LEVELS`] bid sizes (integer counts);
    /// `None` when the book does not publish that many levels, or the row was
    /// read from a `quotes.v1` generation.
    #[serde(default)]
    pub bid_depth: Option<i64>,
    /// The ask side's sum, under the same rule.
    #[serde(default)]
    pub ask_depth: Option<i64>,
    /// The book's ladder, best first, up to [`LADDER_LEVELS`] (`quotes.v3`);
    /// `None` when the book publishes no depth, or the row was read from an
    /// older generation.
    #[serde(default)]
    pub ladder: Option<Vec<LadderLevel>>,
}

impl QuoteRow {
    /// The top of one normalized book as a row of `instrument_id` on
    /// `market`, closing the book's own event second.
    ///
    /// A resting size must be an integer count: `quotes.v2` has no size-scale
    /// column, so a fractional size is refused rather than written at the
    /// wrong magnitude.
    pub fn from_quote(
        instrument_id: &str,
        market: MarketId,
        quote: &CanonicalQuote,
    ) -> Result<QuoteRow, StreamError> {
        type Side = (Option<i64>, Option<i64>, Option<u8>);
        let side = |level: Option<Level>, name: &str| -> Result<Side, StreamError> {
            let Some(level) = level else {
                return Ok((None, None, None));
            };
            if level.size().scale() != 0 {
                return Err(StreamError::QuoteRow {
                    reason: format!(
                        "{instrument_id} {name} size is at scale {}; a resting size is an \
                         integer count",
                        level.size().scale()
                    ),
                });
            }
            Ok((
                Some(level.price().raw()),
                Some(level.size().raw()),
                Some(level.price().scale()),
            ))
        };
        let (bid_price, bid_size, bid_scale) = side(quote.bid(), "bid")?;
        let (ask_price, ask_size, ask_scale) = side(quote.ask(), "ask")?;
        let (bid_depth, ask_depth) = depth_sums(instrument_id, quote.depth())?;
        let ladder = ladder_of(instrument_id, quote.depth())?;
        let pit = quote.pit();
        let occurred_at_ns = pit.occurred_at_ns();
        let row = QuoteRow {
            instrument_id: instrument_id.to_string(),
            market: market.code().to_string(),
            venue: quote.venue().as_str().to_string(),
            ts_ns: occurred_at_ns - occurred_at_ns.rem_euclid(SECOND_NS),
            occurred_at_ns,
            bid_price,
            bid_size,
            ask_price,
            ask_size,
            // `CanonicalQuote` already proved both sides share one scale.
            price_scale: bid_scale.or(ask_scale),
            quality: quote.quality().kind(),
            pit_available_at_ns: pit.available_at_ns(),
            ingested_at_ns: pit.ingested_at_ns(),
            source_id: SOURCE_ID.to_string(),
            revision: 0,
            bid_depth,
            ask_depth,
            ladder,
        };
        row.check()?;
        Ok(row)
    }

    /// The commit key: `(instrument_id, ts_ns, revision)`.
    pub fn key(&self) -> (String, i64, u32) {
        (self.instrument_id.clone(), self.ts_ns, self.revision)
    }

    /// The `quotes.v2` row contract — what a reader may rely on.
    ///
    /// Named identity; `ts_ns` a whole second holding `occurred_at_ns`; the
    /// PIT order `occurred <= available <= ingested`; each side present in both
    /// its columns or absent in both, with a positive price and size;
    /// `price_scale` present exactly when a side is; and a condition the sides
    /// can have (`NORMAL`/`STALE` = `bid < ask`, `LOCKED` = equal, `CROSSED` =
    /// `bid > ask`, `ONE_SIDED` = one side, `EMPTY` = none); the two depth sums
    /// present together or absent together, never negative. Checked when a row
    /// is built, encoded and decoded, so no path writes or reads one that
    /// breaks it.
    pub fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: String| -> Result<(), StreamError> {
            Err(StreamError::QuoteRow {
                reason: format!(
                    "{} at {} revision {}: {reason}",
                    self.instrument_id, self.ts_ns, self.revision
                ),
            })
        };
        if self.instrument_id.trim().is_empty()
            || self.venue.trim().is_empty()
            || self.source_id.trim().is_empty()
        {
            return refuse("instrument, venue and source must be named".to_string());
        }
        if MarketId::from_code(&self.market).is_err() {
            return refuse(format!("{:?} is not a market code", self.market));
        }
        if self.ts_ns.rem_euclid(SECOND_NS) != 0
            || self.occurred_at_ns < self.ts_ns
            || self.occurred_at_ns - self.ts_ns >= SECOND_NS
        {
            return refuse(format!(
                "occurred_at_ns {} is not inside the second the row closes",
                self.occurred_at_ns
            ));
        }
        if self.occurred_at_ns > self.pit_available_at_ns
            || self.pit_available_at_ns > self.ingested_at_ns
        {
            return refuse(format!(
                "clocks {} / {} / {} break occurred <= available <= ingested",
                self.occurred_at_ns, self.pit_available_at_ns, self.ingested_at_ns
            ));
        }
        let side = |price: Option<i64>, size: Option<i64>| -> Result<Option<i64>, String> {
            match (price, size) {
                (None, None) => Ok(None),
                (Some(price), Some(size)) if price > 0 && size > 0 => Ok(Some(price)),
                (Some(price), Some(size)) => Err(format!("level {price} x {size} is not positive")),
                _ => Err("a side is present in both its columns or in neither".to_string()),
            }
        };
        let bid = match side(self.bid_price, self.bid_size) {
            Ok(bid) => bid,
            Err(reason) => return refuse(format!("bid: {reason}")),
        };
        let ask = match side(self.ask_price, self.ask_size) {
            Ok(ask) => ask,
            Err(reason) => return refuse(format!("ask: {reason}")),
        };
        match (self.price_scale, bid.is_some() || ask.is_some()) {
            (None, false) => {}
            (Some(scale), true) if scale <= MAX_SCALE => {}
            (scale, _) => {
                return refuse(format!(
                    "price_scale {scale:?} is present exactly when a side has a price, \
                     within 0..={MAX_SCALE}"
                ));
            }
        }
        match (self.bid_depth, self.ask_depth) {
            (None, None) => {}
            (Some(bid), Some(ask)) if bid >= 0 && ask >= 0 => {}
            (bid, ask) => {
                return refuse(format!(
                    "depth sums {bid:?} / {ask:?} are present together and non-negative"
                ));
            }
        }
        if let Some(ladder) = &self.ladder {
            if ladder.len() > LADDER_LEVELS {
                return refuse(format!(
                    "{} ladder levels (max {LADDER_LEVELS})",
                    ladder.len()
                ));
            }
            for (k, level) in ladder.iter().enumerate() {
                for (price, size, name) in [
                    (level.bid_price, level.bid_size, "bid"),
                    (level.ask_price, level.ask_size, "ask"),
                ] {
                    match (price, size) {
                        (None, None) => {}
                        (Some(price), Some(size)) if price > 0 && size >= 0 => {
                            if self.price_scale.is_none() {
                                return refuse(format!(
                                    "ladder level {} {name} is priced but the row has no price_scale",
                                    k + 1
                                ));
                            }
                        }
                        (price, size) => {
                            return refuse(format!(
                                "ladder level {} {name} {price:?} / {size:?}: present together, \
                                 a positive price and a non-negative size",
                                k + 1
                            ));
                        }
                    }
                }
            }
        }
        let consistent = match (self.quality, bid, ask) {
            (QuoteQualityKind::Normal | QuoteQualityKind::Stale, Some(bid), Some(ask)) => bid < ask,
            (QuoteQualityKind::Locked, Some(bid), Some(ask)) => bid == ask,
            (QuoteQualityKind::Crossed, Some(bid), Some(ask)) => bid > ask,
            (QuoteQualityKind::OneSided, Some(_), None)
            | (QuoteQualityKind::OneSided, None, Some(_))
            | (QuoteQualityKind::Empty, None, None) => true,
            _ => false,
        };
        if !consistent {
            return refuse(format!(
                "a {} book cannot have bid {bid:?} and ask {ask:?}",
                self.quality.code()
            ));
        }
        Ok(())
    }

    /// Whether two rows state the same book for the same second.
    ///
    /// Everything except the two delivery clocks: a restart legitimately
    /// receives the same book at a different instant, and that must not look
    /// like a contradiction — the merge keeps the committed row, so the first
    /// receipt stands. The depth sums are compared where both rows carry them:
    /// a `quotes.v1` row did not record them, which is not another book.
    /// Destructured so that a column added later fails to compile here instead
    /// of silently dropping out of the comparison.
    pub fn same_book(&self, other: &QuoteRow) -> bool {
        let Self {
            instrument_id,
            market,
            venue,
            ts_ns,
            occurred_at_ns,
            bid_price,
            bid_size,
            ask_price,
            ask_size,
            price_scale,
            quality,
            pit_available_at_ns: _,
            ingested_at_ns: _,
            source_id,
            revision,
            bid_depth,
            ask_depth,
            ladder,
        } = self;
        let depth = |a: &Option<i64>, b: &Option<i64>| a.is_none() || b.is_none() || a == b;
        let same_ladder = ladder.is_none() || other.ladder.is_none() || ladder == &other.ladder;
        instrument_id == &other.instrument_id
            && market == &other.market
            && venue == &other.venue
            && ts_ns == &other.ts_ns
            && occurred_at_ns == &other.occurred_at_ns
            && bid_price == &other.bid_price
            && bid_size == &other.bid_size
            && ask_price == &other.ask_price
            && ask_size == &other.ask_size
            && price_scale == &other.price_scale
            && quality == &other.quality
            && source_id == &other.source_id
            && revision == &other.revision
            && depth(bid_depth, &other.bid_depth)
            && depth(ask_depth, &other.ask_depth)
            && same_ladder
    }
}

/// One partition's worth of closed rows, ready for [`QuoteWriter::commit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuoteCommitUnit {
    /// Partition relative to the dataset ([`quotes_partition`]).
    pub partition: String,
    /// New rows, sorted by `(instrument_id, ts_ns, revision)`.
    pub rows: Vec<QuoteRow>,
    /// Upstream provenance: the feed, the session and the id spelling.
    pub source_revisions: Vec<String>,
}

impl QuoteCommitUnit {
    /// New rows in this unit.
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
}

/// What one book did to its instrument's open second.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Observed {
    /// It opened the instrument's second, or is the open second's newer book.
    Held,
    /// It belongs to a later second, so the open one closed.
    Closed,
    /// Its second already closed; it is not written.
    Late,
}

/// The seconds of every instrument's book: one open second each, and the
/// closed rows waiting for a commit (module doc, "When a second closes").
///
/// Bounded by the instruments: one open row and one close mark per instrument,
/// plus the closed rows until the next commit takes them.
#[derive(Debug, Default)]
pub(crate) struct QuoteSeconds {
    /// Per instrument, the second still open: the last book received in it.
    open: BTreeMap<String, QuoteRow>,
    /// Per instrument, the last second closed. A book at or before it is late.
    closed_through: BTreeMap<String, i64>,
    /// Closed rows, in close order.
    pending: Vec<QuoteRow>,
    /// Pipeline instant the oldest pending row closed at.
    pending_since_ns: Option<i64>,
}

impl QuoteSeconds {
    /// Hands one book row to its instrument's open second.
    pub(crate) fn observe(&mut self, row: QuoteRow, now_ns: i64) -> Observed {
        if self
            .closed_through
            .get(&row.instrument_id)
            .is_some_and(|closed| row.ts_ns <= *closed)
        {
            return Observed::Late;
        }
        match self.open.get(&row.instrument_id).map(|open| open.ts_ns) {
            Some(open_ts) if row.ts_ns < open_ts => Observed::Late,
            Some(open_ts) if row.ts_ns == open_ts => {
                self.open.insert(row.instrument_id.clone(), row);
                Observed::Held
            }
            Some(_) => {
                if let Some(closed) = self.open.insert(row.instrument_id.clone(), row) {
                    self.close(closed, now_ns);
                }
                Observed::Closed
            }
            None => {
                self.open.insert(row.instrument_id.clone(), row);
                Observed::Held
            }
        }
    }

    /// Closes every open second that ended at least `grace_ns` before
    /// `now_ns` — or every open second when `force`. Returns how many closed.
    pub(crate) fn close_due(&mut self, now_ns: i64, grace_ns: i64, force: bool) -> usize {
        let due: Vec<String> = self
            .open
            .iter()
            .filter(|(_, row)| {
                force || row.ts_ns.saturating_add(SECOND_NS).saturating_add(grace_ns) <= now_ns
            })
            .map(|(instrument, _)| instrument.clone())
            .collect();
        for instrument in &due {
            if let Some(row) = self.open.remove(instrument) {
                self.close(row, now_ns);
            }
        }
        due.len()
    }

    fn close(&mut self, row: QuoteRow, now_ns: i64) {
        self.closed_through
            .insert(row.instrument_id.clone(), row.ts_ns);
        if self.pending_since_ns.is_none() {
            self.pending_since_ns = Some(now_ns);
        }
        self.pending.push(row);
    }

    /// Closed rows waiting for a commit.
    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Pipeline instant the oldest pending row closed at.
    pub(crate) const fn pending_since_ns(&self) -> Option<i64> {
        self.pending_since_ns
    }

    /// Takes every closed row.
    pub(crate) fn take(&mut self) -> Vec<QuoteRow> {
        self.pending_since_ns = None;
        std::mem::take(&mut self.pending)
    }
}

/// Groups closed rows into one unit per partition of `session`, each sorted by
/// the commit key and carrying the feed, session and id-spelling provenance.
pub(crate) fn quote_commit_units(
    rows: Vec<QuoteRow>,
    session: &SessionSpec,
    buckets: u16,
    id_scheme: IdScheme,
) -> Result<Vec<QuoteCommitUnit>, StreamError> {
    let date = session.date_iso();
    let mut groups: BTreeMap<String, Vec<QuoteRow>> = BTreeMap::new();
    for row in rows {
        let partition = quotes_partition(session.market(), date, &row.instrument_id, buckets)?;
        groups.entry(partition).or_default().push(row);
    }
    // The feed the books came from: the KRX ten-level book or the US level 1.
    let book_tr = match session.market() {
        MarketId::Kr => QUOTE_TR_ID,
        MarketId::Us => OVERSEAS_QUOTE_TR_ID,
    };
    let mut source_revisions = vec![
        format!("{SOURCE_ID}:{book_tr}:{date}"),
        stock_symbol::id_scheme_marker(id_scheme.code()),
    ];
    source_revisions.sort();
    Ok(groups
        .into_iter()
        .map(|(partition, mut rows)| {
            rows.sort_by_key(QuoteRow::key);
            QuoteCommitUnit {
                partition,
                rows,
                source_revisions: source_revisions.clone(),
            }
        })
        .collect())
}

/// The sums of the first [`DEPTH_SUM_LEVELS`] resting sizes of each side of a
/// normalized ladder (best first, a padded slot `None` = 0); `(None, None)`
/// when the book publishes fewer levels. A fractional size is refused, as for
/// the top of book.
fn depth_sums(
    instrument_id: &str,
    depth: &[(Option<Level>, Option<Level>)],
) -> Result<(Option<i64>, Option<i64>), StreamError> {
    if depth.len() < DEPTH_SUM_LEVELS {
        return Ok((None, None));
    }
    let mut sums = [0_i64; 2];
    for (bid, ask) in &depth[..DEPTH_SUM_LEVELS] {
        for (slot, level) in [(0, bid), (1, ask)] {
            let Some(level) = level else { continue };
            if level.size().scale() != 0 {
                return Err(StreamError::QuoteRow {
                    reason: format!(
                        "{instrument_id} depth size is at scale {}; a resting size is an \
                         integer count",
                        level.size().scale()
                    ),
                });
            }
            sums[slot] = sums[slot].checked_add(level.size().raw()).ok_or_else(|| {
                StreamError::QuoteRow {
                    reason: format!("{instrument_id} depth sum overflows"),
                }
            })?;
        }
    }
    Ok((Some(sums[0]), Some(sums[1])))
}

/// The ladder of a normalized book, best first, up to [`LADDER_LEVELS`];
/// `None` when it publishes no depth — as for [`depth_sums`], a book of fewer
/// than [`DEPTH_SUM_LEVELS`] levels (a level-one book's single level is its top
/// of book, already `bid_*`/`ask_*`). A fractional size is refused.
fn ladder_of(
    instrument_id: &str,
    depth: &[(Option<Level>, Option<Level>)],
) -> Result<Option<Vec<LadderLevel>>, StreamError> {
    if depth.len() < DEPTH_SUM_LEVELS {
        return Ok(None);
    }
    let side = |level: &Option<Level>| -> Result<(Option<i64>, Option<i64>), StreamError> {
        let Some(level) = level else {
            return Ok((None, None));
        };
        if level.size().scale() != 0 {
            return Err(StreamError::QuoteRow {
                reason: format!(
                    "{instrument_id} ladder size is at scale {}; a resting size is an integer count",
                    level.size().scale()
                ),
            });
        }
        Ok((Some(level.price().raw()), Some(level.size().raw())))
    };
    let mut out = Vec::with_capacity(depth.len().min(LADDER_LEVELS));
    for (bid, ask) in depth.iter().take(LADDER_LEVELS) {
        let (bid_price, bid_size) = side(bid)?;
        let (ask_price, ask_size) = side(ask)?;
        out.push(LadderLevel {
            bid_price,
            bid_size,
            ask_price,
            ask_size,
        });
    }
    Ok(Some(out))
}

/// One ladder column of `rows`: `pick` of each level, a `NULL` list for a row
/// without a ladder.
fn ladder_column(rows: &[&QuoteRow], pick: impl Fn(&LadderLevel) -> Option<i64>) -> ArrayRef {
    let mut builder = ListBuilder::new(Int64Builder::new());
    for row in rows {
        match &row.ladder {
            Some(ladder) => {
                for level in ladder {
                    builder.values().append_option(pick(level));
                }
                builder.append(true);
            }
            None => builder.append(false),
        }
    }
    Arc::new(builder.finish())
}

/// Builds the `quotes.v3` record batch of `rows`, checking each against the
/// row contract first.
fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a QuoteRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut instrument = Vec::with_capacity(count);
    let mut market = Vec::with_capacity(count);
    let mut venue = Vec::with_capacity(count);
    let mut ts = Vec::with_capacity(count);
    let mut occurred = Vec::with_capacity(count);
    let mut bid_price = Vec::with_capacity(count);
    let mut bid_size = Vec::with_capacity(count);
    let mut ask_price = Vec::with_capacity(count);
    let mut ask_size = Vec::with_capacity(count);
    let mut price_scale = Vec::with_capacity(count);
    let mut quality = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    let mut bid_depth = Vec::with_capacity(count);
    let mut ask_depth = Vec::with_capacity(count);
    let mut held: Vec<&QuoteRow> = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        held.push(row);
        instrument.push(row.instrument_id.clone());
        market.push(row.market.clone());
        venue.push(row.venue.clone());
        ts.push(row.ts_ns);
        occurred.push(row.occurred_at_ns);
        bid_price.push(row.bid_price);
        bid_size.push(row.bid_size);
        ask_price.push(row.ask_price);
        ask_size.push(row.ask_size);
        price_scale.push(row.price_scale);
        quality.push(row.quality.code());
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source.push(row.source_id.clone());
        revision.push(row.revision);
        bid_depth.push(row.bid_depth);
        ask_depth.push(row.ask_depth);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(instrument)),
        Arc::new(StringArray::from(market)),
        Arc::new(StringArray::from(venue)),
        Arc::new(Int64Array::from(ts)),
        Arc::new(Int64Array::from(occurred)),
        Arc::new(Int64Array::from(bid_price)),
        Arc::new(Int64Array::from(bid_size)),
        Arc::new(Int64Array::from(ask_price)),
        Arc::new(Int64Array::from(ask_size)),
        Arc::new(UInt8Array::from(price_scale)),
        Arc::new(StringArray::from(quality)),
        Arc::new(Int64Array::from(available)),
        Arc::new(Int64Array::from(ingested)),
        Arc::new(StringArray::from(source)),
        Arc::new(UInt32Array::from(revision)),
        Arc::new(Int64Array::from(bid_depth)),
        Arc::new(Int64Array::from(ask_depth)),
        ladder_column(&held, |level| level.bid_price),
        ladder_column(&held, |level| level.bid_size),
        ladder_column(&held, |level| level.ask_price),
        ladder_column(&held, |level| level.ask_size),
    ];
    Ok(RecordBatch::try_new(Arc::new(quotes_schema_v3()), columns)?)
}

/// Decodes a committed batch back into rows, each checked against the row
/// contract: a column of the wrong type or a row that breaks the contract is
/// an error, never a skipped row.
fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<QuoteRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
        kind: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::QuoteRow {
                reason: format!("committed batch has no {kind} column {name:?}"),
            })
    }
    let nullable =
        |array: &Int64Array, index: usize| (!array.is_null(index)).then(|| array.value(index));

    let instrument = column::<StringArray>(batch, "instrument_id", "Utf8")?;
    let market = column::<StringArray>(batch, "market", "Utf8")?;
    let venue = column::<StringArray>(batch, "venue", "Utf8")?;
    let ts = column::<Int64Array>(batch, "ts_ns", "Int64")?;
    let occurred = column::<Int64Array>(batch, "occurred_at_ns", "Int64")?;
    let bid_price = column::<Int64Array>(batch, "bid_price", "Int64")?;
    let bid_size = column::<Int64Array>(batch, "bid_size", "Int64")?;
    let ask_price = column::<Int64Array>(batch, "ask_price", "Int64")?;
    let ask_size = column::<Int64Array>(batch, "ask_size", "Int64")?;
    let price_scale = column::<UInt8Array>(batch, "price_scale", "UInt8")?;
    let quality = column::<StringArray>(batch, "quality", "Utf8")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns", "Int64")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns", "Int64")?;
    let source = column::<StringArray>(batch, "source_id", "Utf8")?;
    let revision = column::<UInt32Array>(batch, "revision", "UInt32")?;
    // `quotes.v1` has no depth columns: its rows read with `None` depths.
    let depth_column = |name: &str| -> Result<Option<&Int64Array>, StreamError> {
        match batch.column_by_name(name) {
            None => Ok(None),
            Some(column) => column
                .as_any()
                .downcast_ref::<Int64Array>()
                .map(Some)
                .ok_or_else(|| StreamError::QuoteRow {
                    reason: format!("committed batch column {name:?} is not Int64"),
                }),
        }
    };
    let bid_depth = depth_column("bid_depth")?;
    let ask_depth = depth_column("ask_depth")?;
    // `quotes.v1`/`v2` have no ladder columns: their rows read with no ladder.
    let ladder_column = |name: &str| -> Result<Option<&ListArray>, StreamError> {
        match batch.column_by_name(name) {
            None => Ok(None),
            Some(column) => column
                .as_any()
                .downcast_ref::<ListArray>()
                .map(Some)
                .ok_or_else(|| StreamError::QuoteRow {
                    reason: format!("committed batch column {name:?} is not List<Int64>"),
                }),
        }
    };
    let ladders = [
        ladder_column("bid_ladder_price")?,
        ladder_column("bid_ladder_size")?,
        ladder_column("ask_ladder_price")?,
        ladder_column("ask_ladder_size")?,
    ];
    let ladder_at = |index: usize| -> Result<Option<Vec<LadderLevel>>, StreamError> {
        let [Some(bp), Some(bs), Some(ap), Some(asz)] = ladders else {
            return Ok(None);
        };
        if bp.is_null(index) {
            return Ok(None);
        }
        let values = |list: &ListArray| -> Result<Vec<Option<i64>>, StreamError> {
            let inner = list.value(index);
            let ints = inner.as_any().downcast_ref::<Int64Array>().ok_or_else(|| {
                StreamError::QuoteRow {
                    reason: "a ladder list holds no Int64 items".to_string(),
                }
            })?;
            Ok((0..ints.len())
                .map(|k| (!ints.is_null(k)).then(|| ints.value(k)))
                .collect())
        };
        let (bp, bs, ap, asz) = (values(bp)?, values(bs)?, values(ap)?, values(asz)?);
        if bs.len() != bp.len() || ap.len() != bp.len() || asz.len() != bp.len() {
            return Err(StreamError::QuoteRow {
                reason: "the four ladder lists of a row differ in length".to_string(),
            });
        }
        Ok(Some(
            (0..bp.len())
                .map(|k| LadderLevel {
                    bid_price: bp[k],
                    bid_size: bs[k],
                    ask_price: ap[k],
                    ask_size: asz[k],
                })
                .collect(),
        ))
    };

    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let code = quality.value(index);
        let row = QuoteRow {
            instrument_id: instrument.value(index).to_string(),
            market: market.value(index).to_string(),
            venue: venue.value(index).to_string(),
            ts_ns: ts.value(index),
            occurred_at_ns: occurred.value(index),
            bid_price: nullable(bid_price, index),
            bid_size: nullable(bid_size, index),
            ask_price: nullable(ask_price, index),
            ask_size: nullable(ask_size, index),
            price_scale: (!price_scale.is_null(index)).then(|| price_scale.value(index)),
            quality: QuoteQualityKind::from_code(code).map_err(|err| StreamError::QuoteRow {
                reason: format!("committed quality {code:?}: {err}"),
            })?,
            pit_available_at_ns: available.value(index),
            ingested_at_ns: ingested.value(index),
            source_id: source.value(index).to_string(),
            revision: revision.value(index),
            bid_depth: bid_depth.and_then(|column| nullable(column, index)),
            ask_depth: ask_depth.and_then(|column| nullable(column, index)),
            ladder: ladder_at(index)?,
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// One committed generation of a quotes partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedQuotes {
    /// Generation that was read.
    pub generation: u64,
    /// Instant the generation manifest was committed.
    pub committed_at_ns: i64,
    /// Schema version the files were written under.
    pub schema_version: String,
    /// Upstream provenance recorded in the manifest, in manifest order.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified, in manifest order.
    pub rows: Vec<QuoteRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of a quotes partition.
///
/// `Ok(None)` means nothing is committed there (no `CURRENT`) — a different
/// answer from an error and from an empty generation. A generation written
/// under any version but [`QUOTES_V1`] or [`QUOTES_V2`] is refused (a v1
/// generation reads with `None` depths), and every row is checked
/// against the row contract ([`QuoteRow::check`]). Files that did not verify
/// are reported in `quarantined`, not hidden; whether a partial generation can
/// be used is the caller's call.
pub fn read_committed_quotes(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedQuotes>, StreamError> {
    let partition_dir = layout::partition_dir(root, QUOTES_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, QUOTES_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(root, QUOTES_DATASET, partition, outcome.generation)?;
    if ![QUOTES_V1, QUOTES_V2, QUOTES_V3].contains(&manifest.schema_version()) {
        return Err(StreamError::QuoteRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads {QUOTES_V1}, \
                 {QUOTES_V2} and {QUOTES_V3}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedQuotes {
        generation: outcome.generation,
        committed_at_ns: manifest.committed_at_ns(),
        schema_version: manifest.schema_version().to_string(),
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

/// [`read_committed_quotes`] of **one** instrument: the generation `CURRENT` names, its manifest
/// read once, its files verified as the whole read verifies them (`read_files_where`) and only the
/// instrument's rows decoded into [`QuoteRow`]s — the rows of `instrument` the whole read holds,
/// in the same order (2026-10-30: the desk's flow panel decoded every row of the instrument's
/// bucket, ~56 k rows with their ten-level ladders, to keep one name's).
///
/// # Errors
///
/// As [`read_committed_quotes`].
pub fn read_committed_quotes_of(
    root: &Path,
    partition: &str,
    instrument: &str,
) -> Result<Option<CommittedQuotes>, StreamError> {
    let partition_dir = layout::partition_dir(root, QUOTES_DATASET, partition)?;
    let Some(generation) = layout::read_current(&partition_dir)? else {
        return Ok(None);
    };
    let manifest = read_manifest_at(root, QUOTES_DATASET, partition, generation)?;
    if ![QUOTES_V1, QUOTES_V2, QUOTES_V3].contains(&manifest.schema_version()) {
        return Err(StreamError::QuoteRow {
            reason: format!(
                "partition {partition} generation {generation} is {}; this decoder reads \
                 {QUOTES_V1}, {QUOTES_V2} and {QUOTES_V3}",
                manifest.schema_version()
            ),
        });
    }
    let outcome = read_files_where(
        root,
        &GenerationFiles::of(&manifest),
        Verify::Sha256,
        StringEq {
            column: "instrument_id",
            value: instrument,
        },
    )?;
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedQuotes {
        generation,
        committed_at_ns: manifest.committed_at_ns(),
        schema_version: manifest.schema_version().to_string(),
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

/// What the writer knows about one partition.
#[derive(Debug, Default)]
struct QuotePartition {
    generation: u64,
    rows: BTreeMap<(String, i64, u32), QuoteRow>,
    source_revisions: BTreeSet<String>,
    /// `id-scheme:` value of the generation this state was seeded from.
    committed_id_scheme: Option<String>,
}

impl QuotePartition {
    /// Highest revision held for one instrument's second, if any.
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

/// Commits [`QuoteCommitUnit`]s, holding each partition's full session content
/// (module doc, "A generation is a snapshot; a published revision is closed").
///
/// The generation number is the lake's compare-and-swap guard, read from
/// `CURRENT` on a partition's first touch and carried forward from each
/// returned manifest. Synchronous `std::fs` like
/// [`crate::pipeline::LakeWriter`]: the caller keeps it off the reactor thread.
#[derive(Debug)]
pub struct QuoteWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, QuotePartition>,
    promotions: u64,
    /// The per-second trade flow beside the books (`crate::flow`, SB-64): same root, same writer
    /// identity, so every path that carries the quote writer carries it.
    flow: crate::flow::FlowWriter,
    /// The large prints beside the flow (`crate::large_prints`, DESK-1018 §5.2): the same root
    /// and identity.
    large: crate::large_prints::LargePrintWriter,
}

impl QuoteWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> QuoteWriter {
        let root = root.into();
        let writer_id = writer_id.into();
        QuoteWriter {
            flow: crate::flow::FlowWriter::new(root.clone(), writer_id.clone()),
            large: crate::large_prints::LargePrintWriter::new(root.clone(), writer_id.clone()),
            root,
            writer_id,
            partitions: BTreeMap::new(),
            promotions: 0,
        }
    }

    /// The large-print writer beside the flow (`crate::large_prints`).
    pub fn large_mut(&mut self) -> &mut crate::large_prints::LargePrintWriter {
        &mut self.large
    }

    /// The trade-flow writer beside the books (`crate::flow`).
    pub fn flow_mut(&mut self) -> &mut crate::flow::FlowWriter {
        &mut self.flow
    }

    /// How often a book was appended as a new revision instead of overwriting
    /// a published row. Non-zero after a restart means the restart re-observed
    /// a committed second differently.
    pub const fn promotions(&self) -> u64 {
        self.promotions
    }

    /// Lake root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Rows this writer currently holds for a partition.
    pub fn rows_held(&self, partition: &str) -> usize {
        self.partitions
            .get(partition)
            .map_or(0, |state| state.rows.len())
    }

    /// Merges a unit into its partition and commits the whole partition.
    pub fn commit(&mut self, unit: &QuoteCommitUnit) -> Result<GenerationManifest, StreamError> {
        self.load(&unit.partition)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::QuoteRow {
                reason: format!("partition {} vanished after load", unit.partition),
            });
        };
        // Before the merge: afterwards the committed and the session rows are
        // one map and a mixture of id spellings is already made.
        check_id_scheme(
            &unit.partition,
            state.generation,
            state.committed_id_scheme.as_deref(),
            &unit.source_revisions,
        )?;
        let mut promotions = 0_u64;
        for row in &unit.rows {
            row.check()?;
            match state.rows.get(&row.key()) {
                None => {
                    state.rows.insert(row.key(), row.clone());
                }
                // The same book again: a retry, or a restart that re-observed
                // what is already there. Idempotent.
                Some(existing) if existing.same_book(row) => {}
                // A different book claims a published revision. It is closed —
                // a decision may have read it — so the new book is appended as
                // the next revision (`IMP-50-DATA.md` §9).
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
                        "a committed second was re-observed with another book; appended as a \
                         revision"
                    );
                    promotions += 1;
                    state.rows.insert(promoted.key(), promoted);
                }
            }
        }
        self.promotions = self.promotions.saturating_add(promotions);
        for revision in &unit.source_revisions {
            state.source_revisions.insert(revision.clone());
        }

        let batches = [rows_to_batch(state.rows.values())?];
        let revisions: Vec<String> = state.source_revisions.iter().cloned().collect();
        let manifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: QUOTES_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: QUOTES_V3,
            key_columns: &QUOTES_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        tracing::info!(
            partition = %unit.partition,
            generation = manifest.generation(),
            new_rows = unit.rows.len(),
            total_rows = state.rows.len(),
            "end-of-second books committed"
        );
        Ok(manifest)
    }

    /// Seeds a partition from the committed generation, once.
    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = QuotePartition::default();
        if let Some(committed) = read_committed_quotes(&self.root, partition)? {
            if !committed.quarantined.is_empty() {
                // Committing on top of a partially readable generation would
                // silently drop the rows that could not be read.
                return Err(StreamError::QuoteRow {
                    reason: format!(
                        "partition {partition} generation {} has {} unreadable file(s); \
                         recover it before streaming into it",
                        committed.generation,
                        committed.quarantined.len()
                    ),
                });
            }
            // A generation without the marker predates the canonical path and
            // holds raw provider symbols; one that declares two is reported by
            // the scheme check.
            state.committed_id_scheme = Some(
                id_scheme_of(&committed.source_revisions)
                    .unwrap_or_else(Some)
                    .unwrap_or_else(|| IdScheme::Raw.code().to_string()),
            );
            state
                .source_revisions
                .extend(committed.source_revisions.iter().cloned());
            state.generation = committed.generation;
            for row in committed.rows {
                state.rows.insert(row.key(), row);
            }
            tracing::info!(
                partition = %partition,
                generation = state.generation,
                rows = state.rows.len(),
                "resumed a committed quotes partition"
            );
        }
        self.partitions.insert(partition.to_string(), state);
        Ok(())
    }
}
