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

use std::collections::VecDeque;
use std::path::Path;

use serde::Serialize;
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::config::digest;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BARS_DATASET, BARS_V1, BARS_V2, CommittedBars, read_committed_bars};

use super::{CompositionError, RuntimeComposition, RuntimeInput, TruthView};
use crate::service::Time;

/// Dataset schema versions this source knows how to read. `bars.v1` stays
/// readable — a partition is never rewritten into the newer shape.
const BARS_SCHEMAS: [&str; 2] = [BARS_V1, BARS_V2];
/// Timeframe `NormalizedFact::from_bar` is defined for: it adds exactly one
/// second to reach the interval end.
const BARS_TIMEFRAME: &str = "S1";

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
    /// Carried rather than dropped: a replay over a partially readable
    /// generation is a replay of fewer rows, and the hash must say so.
    pub quarantined: Vec<String>,
}

impl SourceProvenance {
    /// Digest of the whole provenance, for pinning a replay.
    pub fn digest(&self) -> Result<String, SourceError> {
        Ok(digest(&serde_json::to_vec(self)?))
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

/// A bounded, replayable origin of runtime inputs.
///
/// `next` is pull-based on purpose: the composition's queue is bounded and a
/// source that pushed would have to either block inside the data plane or drop.
pub trait MarketSource {
    /// The next input whose recorded admission instant is at or before `upto`,
    /// or `None` when there is none yet.
    ///
    /// The queue order is availability and the gate is the recorded ingest
    /// instant. The two agree for a bar this platform aggregated — it became
    /// knowable to us when we received it — and where a stored generation makes
    /// them disagree the head of the queue waits for its own ingest instant
    /// rather than being silently reordered around.
    fn next(&mut self, upto: Time) -> Result<Option<RuntimeInput>, SourceError>;

    /// Exactly which stored bytes this source is replaying.
    fn provenance(&self) -> SourceProvenance;
}

/// Replays one committed generation of a `bars` partition into runtime inputs.
///
/// The whole generation is decoded when the source is opened, which is what
/// pins it: a later commit changes `CURRENT`, not what this source holds.
#[derive(Debug)]
pub struct LakeReplaySource {
    provenance: SourceProvenance,
    pending: VecDeque<NormalizedFact>,
}

impl LakeReplaySource {
    /// Opens the committed generation of `partition` under the lake `root`.
    ///
    /// `route` and `provider` are the binding the replayed facts enter truth
    /// under; the composition checks both against its own registry, so a fact
    /// cannot be smuggled onto a route the config never bound.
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
        let committed = read_committed_bars(root, partition)?.ok_or_else(|| {
            SourceError::ProvenanceMissing(format!(
                "{partition:?} has no committed generation, so neither its rows nor the instant \
                 they were admitted exist to replay"
            ))
        })?;
        readable(&committed, ingest)?;

        // Manifest order is the lake's own stable order — `(instrument_id,
        // ts_ns, revision)`, the bar identity of `IMP-50-DATA.md` §8 — so the
        // row index below is a real per-source sequence, not a scan artefact.
        let mut ordered: Vec<(i64, u64, String, NormalizedFact)> =
            Vec::with_capacity(committed.rows.len());
        for (index, row) in committed.rows.iter().enumerate() {
            // Per row, because that is the whole point of the row clock: the
            // generation instant is one number for rows that arrived minutes
            // apart. `from_bar` re-applies the PIT-4 order to whichever clock
            // this is, so a stored instant that precedes publication is refused
            // here rather than admitted to truth.
            let ingested_at_ns = match ingest {
                IngestClock::Row => row.ingested_at_ns.ok_or_else(|| {
                    SourceError::ProvenanceMissing(format!(
                        "{} at {} revision {} carries no receipt instant",
                        row.instrument_id, row.ts_ns, row.revision
                    ))
                })?,
                IngestClock::GenerationCommit => committed.committed_at_ns,
            };
            let fact =
                NormalizedFact::from_bar(row, provider.clone(), route.to_string(), ingested_at_ns)
                    .map_err(SourceError::Row)?;
            let source_seq = u64::try_from(index)
                .map_err(|_| SourceError::Contract("generation row index overflows".into()))?;
            let stable_id = format!("{}|{}|{}", row.instrument_id, row.ts_ns, row.revision);
            ordered.push((fact.available_at_ns, source_seq, stable_id, fact));
        }
        // Availability decides the order — a row is replayable when it became
        // knowable — and the tie-break is `OrderingKey`'s tail rule
        // (`stock_domain::time::OrderingKey`: source sequence, then stable id).
        // `engine_delivery_seq` is deliberately absent: nothing has been
        // delivered to an engine yet, and the composition assigns that number
        // when it admits the fact.
        ordered.sort_by(|left, right| (left.0, left.1, &left.2).cmp(&(right.0, right.1, &right.2)));

        Ok(Self {
            provenance: SourceProvenance {
                kind: "LAKE_REPLAY",
                dataset: BARS_DATASET.to_string(),
                partition: partition.to_string(),
                generation: committed.generation,
                schema_version: committed.schema_version,
                committed_at_ns: committed.committed_at_ns,
                ingest_clock: ingest,
                route: route.to_string(),
                provider,
                rows: ordered.len(),
                quarantined: committed.quarantined,
            },
            pending: ordered.into_iter().map(|(_, _, _, fact)| fact).collect(),
        })
    }

    /// Facts not yet emitted.
    pub fn remaining(&self) -> usize {
        self.pending.len()
    }
}

impl MarketSource for LakeReplaySource {
    fn next(&mut self, upto: Time) -> Result<Option<RuntimeInput>, SourceError> {
        match self.pending.front() {
            Some(fact) if fact.ingested_at_ns <= upto.unix_ns => {}
            // Either exhausted, or the recorded admission instant is still in
            // the caller's future. Withholding is not the same as finishing,
            // and neither is a reason to move the clock on the datum.
            _ => return Ok(None),
        }
        let fact = self
            .pending
            .pop_front()
            .ok_or_else(|| SourceError::Contract("queue emptied concurrently".into()))?;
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

/// Drives a source into the composition up to `upto`.
///
/// Pure in the sense that matters here: no clock is read, no file is named and
/// nothing is retried behind the caller's back. The instant every input is
/// applied at is `upto`, the caller's, which is why the same source and the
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
    let mut backpressured = Vec::new();
    while let Some(input) = source.next(upto)? {
        let refused = composition.apply(input, upto)?;
        if refused.is_empty() {
            applied += 1;
        } else {
            backpressured = refused;
            break;
        }
    }
    Ok(SourceDrain {
        applied,
        views: composition.drain(upto)?,
        backpressured,
    })
}
