//! Where the runtime's data plane gets its inputs.
//!
//! Until now the only way into [`RuntimeComposition::apply`] was a line of JSON
//! on stdin (`local.rs`). That is enough for a drill and for a journal replay,
//! and it is not a market: the bars this platform commits to the lake
//! (`stock_stream::pipeline::LakeWriter`) had no path back into common truth.
//! [`MarketSource`] is that path, [`LakeReplaySource`] is its first
//! implementation, and [`LakeTailSource`](super::lake_tail::LakeTailSource)
//! follows the day's partitions as the collector commits them.
//!
//! # What a source may and may not do
//!
//! A source **transports**. It does not decide, score, or repair. Every datum
//! it emits carries the clocks it was stored with, so the composition applies
//! exactly the same PIT-4 test to a replayed row as to a live frame. In
//! particular a source never stamps "now" onto a datum it read from disk: a
//! replay that regenerates the ingest clock reproduces the values of a run and
//! not its delivery, and delivery is what decides whether a fact was late.
//!
//! # The ingest clock of a committed bar
//!
//! Which clock a replayed row is aged from depends on the version the partition
//! was committed under, and [`IngestClock`] makes the choice explicit rather
//! than inventing one:
//!
//! * [`IngestClock::Row`] — take it from the row's own `ingested_at_ns`, the
//!   instant the streaming process received that bar. Only `bars.v2`
//!   (`stock_domain::arrow_schema::bars_schema_v2`) has the column; `bars.v1`
//!   carries `ts_ns` and `pit_available_at_ns` and no ingest column at all, so
//!   asking for the row clock there is [`SourceError::ProvenanceMissing`], not a
//!   silent fallback.
//! * [`IngestClock::GenerationCommit`] — the generation manifest's
//!   `committed_at_ns`: the recorded instant this system made those rows
//!   durable. Available for both versions and the only choice for `bars.v1`. It
//!   is coarser than per-row receipt — one number for every row of the
//!   generation, including rows a merge carried over from an earlier commit, so
//!   it dates old rows later than they arrived — and it is **read, never
//!   regenerated**, so two replays of one generation agree exactly.
//!
//! Either way the provenance records the clock *and* the schema version it came
//! from, so no consumer has to guess which of the two it is looking at.
//!
//! # Delivery order
//!
//! A replay hands its facts out in the order they were **received** — the
//! ingest clock above, never availability first: `STRATEGY.md` §3-5 makes
//! timestamps metadata rather than the causal key, and `DELIVERY_REPLAY`
//! (§3-6) reproduces the ingest delay *and order*. A bar that became knowable
//! early and reached us late therefore comes after the bars received before
//! it, and never holds them back. What the stored bytes do not order is broken
//! by a declared rule, the same one the live tail
//! ([`LakeTailSource`](super::lake_tail::LakeTailSource)) uses: rows received
//! at one instant — one frame or one idle tick of the streaming process, which
//! records no finer arrival sequence — go by availability, then by the lake's
//! stable row order `(instrument_id, ts_ns, revision)`. So:
//!
//! | clock | order | reproduces delivery |
//! |---|---|---|
//! | [`IngestClock::Row`] (`bars.v2`) | row receipt instant → availability → lake order | yes, to the receipt instant ([`SourceProvenance::reproduces_delivery`]) |
//! | [`IngestClock::GenerationCommit`] | one instant for the generation → availability → lake order | **no**: the receipt order was never recorded, and this is an availability-ordered replay dated at the commit |
//!
//! A replay of the lake reproduces what the streaming process received. The
//! runtime that followed the day live read it one lake commit and one tail
//! probe later; what it actually took, and when, is its own journal's record.
//!
//! # Bounds
//!
//! [`LakeReplaySource::open`] refuses a generation whose manifest records
//! more than [`REPLAY_MAX_ROWS`] rows before decoding any file of it, and
//! holds the decoded rows once: each fact is built from its row when it is
//! handed out (every row is converted once at open as well, so a row that
//! cannot become a fact refuses the whole generation there and not halfway
//! through a replay).
//!
//! # One price scale per market
//!
//! A lake row keeps the smallest price scale exact for it, so the rows of one
//! market arrive at different scales (a US name at 2, a sub-dollar one at 4).
//! Every lake reader of the runner — this replay, the tail, the daily source
//! and the quote reader — brings a row's prices, turnover included, up to the
//! market's one scale (`stock_domain::market::MarketId::price_scale`) before
//! anything is built from it ([`at_market_scale`]); the planner compares
//! scenario prices and ADV at the account's money scale, which is that same
//! scale. Nothing is ever rounded. A bar finer than the market scale is
//! refused when it is also finer than the deepest scale the lake's bar
//! producers write ([`FINEST_LAKE_PRICE_SCALE`], 4 — so for US, whose scale is
//! 4, every finer row); one within it is kept at its own scale, because the
//! only such rows are a market's context lanes in points, not money — a KR
//! index benchmark at 2 (`derive_acc.rs`) — and a tradable row there would
//! reach the planner at another scale than the account's and be refused
//! there (`SCALE_MISMATCH`), never rounded. A book (only tradables have one)
//! finer than the market scale is refused.
//!
//! # Files that did not verify
//!
//! A generation with a quarantined file is refused whole
//! ([`SourceError::ProvenanceMissing`]), as the tail, the daily source and the
//! quote reader refuse it: the rows of that file are missing, and a replay of
//! the rest would hand common truth `HEALTHY` bars of a partition that is not
//! whole.

use std::path::Path;

use serde::Serialize;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::config::digest;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{
    BARS_DATASET, BARS_V1, BARS_V2, BarRow, CommittedBars, read_committed_bars_within,
};

use super::{CompositionError, RuntimeComposition, RuntimeInput, TruthView};
use crate::service::Time;

/// Dataset schema versions this source knows how to read. `bars.v1` stays
/// readable — a partition is never rewritten into the newer shape.
const BARS_SCHEMAS: [&str; 2] = [BARS_V1, BARS_V2];
/// Timeframe `NormalizedFact::from_bar` is defined for: it adds exactly one
/// second to reach the interval end.
const BARS_TIMEFRAME: &str = "S1";

/// Most rows one [`LakeReplaySource`] opens (module doc, "Bounds").
///
/// `[U]` prior: a whole regular session of the collector at its subscription
/// cap — at most `stock_feed::alloc::KIS_WS_SUBSCRIPTION_CAP_DEFAULT` (40)
/// instruments, each trading every one of a 6.5-hour session's 23,400
/// seconds, is 936,000 rows — fits one bucket partition. At an estimated
/// 0.3 KiB a decoded row (not measured) the cap is about 0.3 GiB held. A
/// larger generation is refused before it is decoded, never truncated.
pub const REPLAY_MAX_ROWS: u64 = 1_000_000;

/// Which recorded clock a replayed datum's `ingested_at_ns` comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IngestClock {
    /// The row's own `ingested_at_ns`. Present in `bars.v2`, absent from
    /// `bars.v1`.
    Row,
    /// The generation manifest's `committed_at_ns`.
    GenerationCommit,
}

/// Exactly which stored bytes a source is replaying.
///
/// Pinned when the source is opened, so a writer that commits a newer
/// generation underneath a running replay cannot change what that replay is
/// reading — and [`SourceProvenance::digest`] can be folded into a replay hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SourceProvenance {
    /// Kind of source, so two provenances of different kinds never collide.
    pub kind: &'static str,
    /// Lake dataset.
    pub dataset: String,
    /// Partition below the dataset.
    pub partition: String,
    /// Generation `CURRENT` named when the source was opened.
    pub generation: u64,
    /// Schema version the generation was written under.
    pub schema_version: String,
    /// Commit instant of that generation.
    pub committed_at_ns: i64,
    /// Which clock the emitted facts' `ingested_at_ns` came from.
    pub ingest_clock: IngestClock,
    /// Provider registry route the facts are stamped with.
    pub route: String,
    /// Provider the facts are attributed to.
    pub provider: ProviderId,
    /// Rows this source will emit.
    pub rows: usize,
    /// Files of the generation that did not verify, `path: reason`.
    ///
    /// Empty for every lake source that hands facts out: the replay, the
    /// daily source and the tail refuse a generation with one (module doc,
    /// "Files that did not verify"). Kept in the provenance — and so in its
    /// digest — so that a reader that ever carries one says so.
    pub quarantined: Vec<String>,
    /// The instruments the source read the generation for, and what of the
    /// generation it left out; `None` for a source that reads every row.
    ///
    /// Absent from the digest when `None`, so a source without a universe
    /// keeps the digest it always had; a restricted source's digest names its
    /// universe, so a journal's cursor never counts another universe's bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub universe: Option<UniverseScope>,
}

/// What a lake source restricted to a universe of instruments read and left
/// out of one generation (`lake_daily.rs`, "The universe"). Nothing it left
/// out becomes a fact, a coverage statement or a covered session — and all of
/// it is counted here, never dropped without a trace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UniverseScope {
    /// sha256 of the universe's instrument ids, sorted, one per line.
    pub universe_sha256: String,
    /// Instruments in the universe.
    pub instruments: usize,
    /// Rows of the generation whose instrument is outside the universe.
    pub outside_rows: usize,
    /// `bar-status` statements (`NO_TRADE`, `MISSING`) of the generation about
    /// an instrument outside the universe.
    pub outside_statements: usize,
    /// Distinct instruments of those rows and statements.
    pub outside_instruments: usize,
}

impl SourceProvenance {
    /// Digest of the whole provenance, for pinning a replay.
    pub fn digest(&self) -> Result<String, SourceError> {
        Ok(digest(&serde_json::to_vec(self)?))
    }

    /// Whether the facts come out in the order, and at the instants, they
    /// were received (module doc, "Delivery order"): only under the row
    /// ingest clock. A generation-commit replay dates every row at one commit
    /// instant and orders them by availability — it is not `DELIVERY_REPLAY`
    /// evidence, and a run fed by one must not be recorded as that mode.
    pub fn reproduces_delivery(&self) -> bool {
        self.ingest_clock == IngestClock::Row
    }
}

/// Why a source could not produce an input.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    /// The stored bytes do not record what a replay would have to invent.
    #[error("source provenance is missing: {0}")]
    ProvenanceMissing(String),
    /// The source was asked for something it does not implement.
    #[error("source contract: {0}")]
    Contract(String),
    /// A stored row could not become a normalized fact.
    #[error("stored row refused: {0}")]
    Row(String),
    /// Partitions a tail could not read this round, `partition: reason`
    /// each; every other partition was read.
    #[error("partitions not read: {}", .0.join("; "))]
    Unread(Vec<String>),
    /// The lake or its decoder refused.
    #[error(transparent)]
    Stream(#[from] stock_stream::error::StreamError),
    /// The composition refused an input this source produced.
    #[error(transparent)]
    Composition(#[from] CompositionError),
    /// Provenance could not be serialized.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// Refuses a committed `bars` generation `ingest` cannot be read from: a
/// schema this crate does not read, the row clock asked of `bars.v1` (which
/// never recorded it), and a generation with no commit instant under the
/// commit clock.
pub(super) fn readable(committed: &CommittedBars, ingest: IngestClock) -> Result<(), SourceError> {
    if !BARS_SCHEMAS.contains(&committed.schema_version.as_str()) {
        return Err(SourceError::Contract(format!(
            "{} is none of {}",
            committed.schema_version,
            BARS_SCHEMAS.join(", ")
        )));
    }
    match ingest {
        // `bars.v1` has `ts_ns` and `pit_available_at_ns`; the instant the
        // streaming process received the row was never written down.
        IngestClock::Row if committed.schema_version == BARS_V1 => {
            Err(SourceError::ProvenanceMissing(format!(
                "{BARS_V1} carries no per-row ingest clock, so the receipt instant of these \
                 rows was never recorded"
            )))
        }
        IngestClock::GenerationCommit if committed.committed_at_ns <= 0 => {
            Err(SourceError::ProvenanceMissing(format!(
                "generation {} records no commit instant",
                committed.generation
            )))
        }
        IngestClock::Row | IngestClock::GenerationCommit => Ok(()),
    }
}

/// Refuses a committed generation with a file that did not verify (module
/// doc, "Files that did not verify"): its rows are not all there.
pub(super) fn whole(partition: &str, committed: &CommittedBars) -> Result<(), SourceError> {
    if committed.quarantined.is_empty() {
        return Ok(());
    }
    Err(SourceError::ProvenanceMissing(format!(
        "{partition:?} generation {} has files that did not verify: {}",
        committed.generation,
        committed.quarantined.join("; ")
    )))
}

/// The instant `row` was received under `ingest`: its own `ingested_at_ns`,
/// or the generation's commit instant.
fn ingest_of(row: &BarRow, ingest: IngestClock, committed_at_ns: i64) -> Result<i64, SourceError> {
    match ingest {
        IngestClock::Row => row.ingested_at_ns.ok_or_else(|| {
            SourceError::ProvenanceMissing(format!(
                "{} at {} revision {} carries no receipt instant",
                row.instrument_id, row.ts_ns, row.revision
            ))
        }),
        IngestClock::GenerationCommit => Ok(committed_at_ns),
    }
}

/// The deepest price scale the lake's bar producers write: the legacy
/// migration's `MAX_PRICE_SCALE` (`stock-migrate`) and the daily ingest's
/// (`python/stockbot_io/normalize/bars.py`, the commit's scale bound).
pub const FINEST_LAKE_PRICE_SCALE: u8 = 4;

/// Brings every price of `row` — `open` `high` `low` `close`, and `turnover`,
/// which the lake keeps at the price scale — up to its market's one price
/// scale ([`MarketId::price_scale`]), exactly (`Fixed::normalize_to`); a row
/// finer than the market's scale and within [`FINEST_LAKE_PRICE_SCALE`] is a
/// context lane in points and keeps its own (module doc, "One price scale per
/// market"). Refused ([`SourceError::Row`]), never rounded: a row finer than
/// both, a market code outside the contract, and a value the rescale takes
/// out of `i64`.
pub(crate) fn at_market_scale(row: &mut BarRow) -> Result<(), SourceError> {
    let at = |row: &BarRow| {
        format!(
            "{} at {} revision {}",
            row.instrument_id, row.ts_ns, row.revision
        )
    };
    let market = MarketId::from_code(&row.market)
        .map_err(|error| SourceError::Row(format!("{}: {error}", at(row))))?;
    let scale = market.price_scale();
    if row.price_scale == scale {
        return Ok(());
    }
    if row.price_scale > scale && row.price_scale <= FINEST_LAKE_PRICE_SCALE {
        return Ok(());
    }
    if row.price_scale > scale {
        return Err(SourceError::Row(format!(
            "{}: price scale {} is finer than the {market} price scale {scale}",
            at(row),
            row.price_scale
        )));
    }
    let from = row.price_scale;
    let label = at(row);
    let up = |raw: i64| {
        Fixed::new(raw, from)
            .and_then(|value| value.normalize_to(scale))
            .map(Fixed::raw)
            .map_err(|error| {
                SourceError::Row(format!(
                    "{label}: to the {market} price scale {scale}: {error}"
                ))
            })
    };
    let open = up(row.open)?;
    let high = up(row.high)?;
    let low = up(row.low)?;
    let close = up(row.close)?;
    let turnover = row.turnover.map(up).transpose()?;
    (row.open, row.high, row.low, row.close, row.turnover) = (open, high, low, close, turnover);
    row.price_scale = scale;
    Ok(())
}

/// A bounded, replayable origin of runtime inputs.
///
/// `next` is pull-based on purpose: the composition's queue is bounded and a
/// source that pushed would have to either block inside the data plane or drop.
pub trait MarketSource {
    /// The next input whose recorded admission instant is at or before `upto`,
    /// or `None` when there is none yet.
    ///
    /// The queue order is the recorded delivery order — the ingest instant,
    /// with the declared tie-break (module doc, "Delivery order") — and the
    /// gate is that same instant: nothing is handed out before it, and a fact
    /// received late never holds back one received before it.
    fn next(&mut self, upto: Time) -> Result<Option<RuntimeInput>, SourceError>;

    /// Exactly which stored bytes this source is replaying.
    fn provenance(&self) -> SourceProvenance;
}

/// Replays one committed generation of a `bars` partition into runtime inputs.
///
/// The whole generation is decoded when the source is opened, which is what
/// pins it: a later commit changes `CURRENT`, not what this source holds. It
/// holds the rows, at most [`REPLAY_MAX_ROWS`] of them, in delivery order, and
/// builds each fact when it hands it out.
#[derive(Debug)]
pub struct LakeReplaySource {
    provenance: SourceProvenance,
    /// The generation's rows in delivery order (module doc).
    rows: Vec<BarRow>,
    /// Rows handed out: `rows[next]` is the head.
    next: usize,
}

impl LakeReplaySource {
    /// Opens the committed generation of `partition` under the lake `root`.
    ///
    /// `route` and `provider` are the binding the replayed facts enter truth
    /// under; the composition checks both against its own registry, so a fact
    /// cannot be smuggled onto a route the config never bound.
    ///
    /// Refused: a partition that is not `tf=S1`, one with no committed
    /// generation, a generation over [`REPLAY_MAX_ROWS`] rows or with a file
    /// that did not verify, a clock the generation cannot give, and a row that
    /// cannot become a fact.
    pub fn open(
        root: &Path,
        partition: &str,
        route: &str,
        provider: ProviderId,
        ingest: IngestClock,
    ) -> Result<Self, SourceError> {
        if !partition
            .split('/')
            .any(|segment| segment == format!("tf={BARS_TIMEFRAME}"))
        {
            return Err(SourceError::Contract(format!(
                "{partition:?} is not a tf={BARS_TIMEFRAME} partition; the bar interval of any \
                 other timeframe is not one second and this source would mislabel it"
            )));
        }
        let committed =
            read_committed_bars_within(root, partition, REPLAY_MAX_ROWS)?.ok_or_else(|| {
                SourceError::ProvenanceMissing(format!(
                    "{partition:?} has no committed generation, so neither its rows nor the \
                     instant they were admitted exist to replay"
                ))
            })?;
        readable(&committed, ingest)?;
        whole(partition, &committed)?;
        let CommittedBars {
            generation,
            committed_at_ns,
            schema_version,
            mut rows,
            quarantined,
            ..
        } = committed;

        // Every row is brought to its market's price scale and becomes a fact
        // once here, so a row that cannot is refused
        // with the generation rather than halfway through a replay. Per row,
        // because that is the whole point of the row clock: the generation
        // instant is one number for rows that arrived minutes apart.
        // `from_bar` re-applies the PIT-4 order to whichever clock this is, so
        // a stored instant that precedes publication is refused here rather
        // than admitted to truth.
        for row in &mut rows {
            at_market_scale(row)?;
            let ingested_at_ns = ingest_of(row, ingest, committed_at_ns)?;
            NormalizedFact::from_bar(row, provider.clone(), route.to_string(), ingested_at_ns)
                .map_err(SourceError::Row)?;
        }
        // Delivery order (module doc): the receipt instant, then availability.
        // The sort is stable, so rows equal on both keep the manifest order —
        // the lake's `(instrument_id, ts_ns, revision)` — which is the
        // `OrderingKey` tail rule (`stock_domain::time::OrderingKey`: source
        // sequence, then stable id) with the manifest index as the source
        // sequence. Every row has its instant (checked above). The engine's
        // own `engine_delivery_seq` is assigned when the composition admits a
        // fact, in exactly this order.
        rows.sort_by_key(|row| {
            (
                ingest_of(row, ingest, committed_at_ns).unwrap_or(i64::MAX),
                row.pit_available_at_ns,
            )
        });

        Ok(Self {
            provenance: SourceProvenance {
                kind: "LAKE_REPLAY",
                dataset: BARS_DATASET.to_string(),
                partition: partition.to_string(),
                generation,
                schema_version,
                committed_at_ns,
                ingest_clock: ingest,
                route: route.to_string(),
                provider,
                rows: rows.len(),
                quarantined,
                universe: None,
            },
            rows,
            next: 0,
        })
    }

    /// Facts not yet emitted.
    pub fn remaining(&self) -> usize {
        self.rows.len().saturating_sub(self.next)
    }
}

impl MarketSource for LakeReplaySource {
    fn next(&mut self, upto: Time) -> Result<Option<RuntimeInput>, SourceError> {
        let Some(row) = self.rows.get(self.next) else {
            return Ok(None);
        };
        let ingested_at_ns = ingest_of(
            row,
            self.provenance.ingest_clock,
            self.provenance.committed_at_ns,
        )?;
        // The recorded admission instant is still in the caller's future.
        // Withholding is not the same as finishing, and neither is a reason
        // to move the clock on the datum.
        if ingested_at_ns > upto.unix_ns {
            return Ok(None);
        }
        let fact = NormalizedFact::from_bar(
            row,
            self.provenance.provider.clone(),
            self.provenance.route.clone(),
            ingested_at_ns,
        )
        .map_err(SourceError::Row)?;
        self.next += 1;
        Ok(Some(RuntimeInput::Fact { fact }))
    }

    fn provenance(&self) -> SourceProvenance {
        self.provenance.clone()
    }
}

/// What one drive of a source through the composition produced.
#[derive(Debug)]
pub struct SourceDrain {
    /// Inputs admitted to the bounded queue.
    pub applied: usize,
    /// Views the drained facts produced, in engine delivery order.
    pub views: Vec<TruthView>,
    /// Facts the queue refused. Ownership is the caller's: re-offer or journal
    /// them, never drop them.
    pub backpressured: Vec<NormalizedFact>,
}

/// Drives a source into the composition up to `upto`, one delivery instant
/// at a time.
///
/// Every fact is applied at its own recorded ingest instant, and the
/// composition is drained at that instant before the clock moves on to the
/// next one — so a decision the engine would have made between two
/// deliveries is made there, on what had arrived by then, and not collapsed
/// onto `upto` (`DELIVERY_REPLAY`, module doc). Facts received at one instant
/// are applied together and drained once. The instant never goes back: a
/// fact whose receipt precedes the composition's clock (handed out late — a
/// tail row read after later ones — or left behind by an earlier drive's
/// backpressure) is applied at the clock. An input that is not a fact
/// records no instant and is applied at `upto`, the runner's rule. Last, the
/// composition is drained at `upto`.
///
/// Pure in the sense that matters here: no clock is read, no file is named and
/// nothing is retried behind the caller's back, so the same source and the
/// same `upto` produce the same views.
///
/// Backpressure stops the drive. Continuing would mean either dropping the
/// refused fact or holding an unbounded backlog inside the driver, and both of
/// those hide a queue that is already full.
pub fn drain_source<S: MarketSource + ?Sized>(
    source: &mut S,
    composition: &mut RuntimeComposition,
    upto: Time,
) -> Result<SourceDrain, SourceError> {
    let mut applied = 0;
    let mut views = Vec::new();
    let mut backpressured = Vec::new();
    let mut held: Option<RuntimeInput> = None;
    while backpressured.is_empty() {
        let first = match held.take() {
            Some(input) => input,
            None => match source.next(upto)? {
                Some(input) => input,
                None => break,
            },
        };
        let at = delivery_instant(&first, composition.clock(), upto);
        let mut input = first;
        loop {
            let refused = composition.apply(input, at)?;
            if !refused.is_empty() {
                backpressured = refused;
                break;
            }
            applied += 1;
            match source.next(upto)? {
                Some(next)
                    if delivery_instant(&next, composition.clock(), upto).unix_ns == at.unix_ns =>
                {
                    input = next;
                }
                Some(next) => {
                    held = Some(next);
                    break;
                }
                None => break,
            }
        }
        views.extend(composition.drain(at)?);
    }
    views.extend(composition.drain(upto)?);
    Ok(SourceDrain {
        applied,
        views,
        backpressured,
    })
}

/// The instant [`drain_source`] applies `input` at, given the composition's
/// `clock` and the caller's `upto`: a fact's recorded ingest instant — never
/// before the clock, never after `upto` — on the monotonic axis at `upto`'s
/// offset, never before the clock's; `upto` for any other input.
fn delivery_instant(input: &RuntimeInput, clock: Time, upto: Time) -> Time {
    let RuntimeInput::Fact { fact } = input else {
        return upto;
    };
    let at = fact.ingested_at_ns.min(upto.unix_ns);
    if at <= clock.unix_ns {
        return clock;
    }
    Time {
        unix_ns: at,
        monotonic_ns: upto
            .monotonic_ns
            .saturating_sub(upto.unix_ns.saturating_sub(at))
            .max(clock.monotonic_ns),
    }
}
