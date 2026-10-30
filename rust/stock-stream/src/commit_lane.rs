//! Commit lanes: the window's lake commits, off the collector's event loop.
//!
//! ```text
//!  serve() ── frame → pipeline → take_ready ──▶ Lane (bounded channel) ──▶ writer thread
//!                                                                        drain what is queued
//!                                                                        coalesce by partition
//!                                                                        one full rewrite each
//! ```
//!
//! # Why
//!
//! A lake generation is a snapshot: every commit rewrites its whole partition
//! (`crate::pipeline::LakeWriter`), so a commit costs what the partition holds,
//! and that grows all session. On the event loop the commits took three
//! quarters of its time by the afternoon and the socket's frames queued behind
//! them (2026-10-22, US: 6–10 min of lag, stops on stale prints). Here every
//! writer runs on a thread of its own, fed by a bounded channel; the loop only
//! hands units over.
//!
//! # What is kept
//!
//! * **The snapshot contract.** Each writer is the same `LakeWriter` /
//!   `QuoteWriter` / … owned by exactly one thread, used in queue order: the
//!   generation number is carried forward as before and every commit is still a
//!   full rewrite. Nothing appends.
//! * **Coalescing is sequential commits, fewer times.** The units drained in one
//!   batch that name one partition are concatenated in queue order and committed
//!   once: the writers merge row by row into their keyed maps (an identical row
//!   is nothing, a differing one the next revision), so the merged unit leaves
//!   the partition exactly as the sequence of commits would have, minus the
//!   intermediate generations.
//! * **A writer failure is fatal.** The thread stores the error, says so on the
//!   fault channel and exits; the loop returns it (`Lane::send` on a closed lane
//!   returns it too). Nothing is dropped in silence.
//! * **A stop loses no rows.** [`Lane::close`] (and `Drop`) close the channel,
//!   let the thread commit what is queued, and join it.
//! * **Order where a contract needs it.** Coverage vouches for bars: in a
//!   drained batch every bar unit is committed before any coverage job, so
//!   coverage is never ahead of the bars queued before it.
//!
//! # Back-pressure
//!
//! A full channel makes [`Lane::send`] wait — the loop slows rather than drop
//! rows — and the wait is counted and timed in the lane's [`WriterView`].
//!
//! # The tape lane's window
//!
//! The REST tape hands over a batch per poll, and its lane committed each as
//! it came: measured 2026-10-29/30, US `bars_rest` took 126,315 generations in
//! one session (≈ 20 a minute per bucket) and KR 51,636 (≈ 8), `bars_rest_coverage`
//! KR 27,000–61,000 a day — each a generation directory, a Parquet file and a
//! manifest, besides the lock, staging and `CURRENT` files of the commit. The
//! kernel's nonpaged pool grew ≈ 118 MB an hour in sessions, in the tags of
//! per-file structures — file objects, NTFS FCBs, filter stream contexts
//! (2026-10-30).
//!
//! [`Lane::spawn_windowed`] gathers instead: at most one batch per window,
//! counted from the previous batch's start (after a quiet stretch the first
//! batch goes at once), each partition committed once in it. The tape lane's
//! window is [`TAPE_COMMIT_WINDOW`], 10 s — at most 6 commits a minute per
//! bucket. What bounds it:
//!
//! * the REST book (`crate::tape`, "The REST book"): a name the socket does not
//!   carry is sized on the book the tape fetched with its minutes, judged by
//!   its receipt against the runner's 30 s quote tolerance, and the runner
//!   decides once the minute is on the lake — the window adds up to its length
//!   to that book's age at the decision; 10 s leaves two thirds of the
//!   tolerance to everything else;
//! * the runner's minute lanes (`stock-host` `lake_tail.rs`): a minute is polled
//!   0–60 s after it ends; the window adds at most 10 s to that;
//! * the extended-session stops and the open-call check (`stock-host`
//!   `extended_tape.rs`) read `bars_rest_ext`, `bars_nxt` and `open_auction`
//!   with the commit cycle as their latency: a batch that carries any of them
//!   is urgent ([`LaneWriter::urgent`]) and ends the wait at once, with what was
//!   gathered before it.
//!
//! A crash loses what the window holds, at most 10 s of polls, and nothing a
//! restart cannot fetch again: a restarted tape's first contact pages every
//! lane back to the session's open (`crate::tape`, "A minute is complete").
//! A close ([`Lane::close`], a window's end) ends the wait at once.
//!
//! The socket's lanes keep no window: `bars` S1, `quotes` and `trade_flow` are
//! read by the runner's planner, management and preflight at the decision
//! instant against the 30 s quote tolerance (FIX-1029 Q: 153 exits refused at
//! a 36 s book) and by execd's fills, and a socket row not committed before a
//! crash is not fetched again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use stock_domain::market::MarketId;
use tokio::sync::mpsc;

use crate::coverage::{CoverageRow, CoverageWriter};
use crate::error::StreamError;
use crate::flow::FlowCommitUnit;
use crate::investor_intraday::{InvestorCommitUnit, InvestorIntradayWriter};
use crate::large_prints::LargePrintCommitUnit;
use crate::pipeline::{CommitUnit, LakeWriter};
use crate::quotes::{QuoteCommitUnit, QuoteWriter};
use crate::ranks::{RankCommitUnit, RankWriter};
use crate::rest_coverage::{RestCoverageUnit, RestCoverageWriter};
use crate::sector_index::{SectorIndexCommitUnit, SectorIndexWriter};
use crate::tape::TapeBatch;
use crate::vi::{ViCommitUnit, ViWriter};

/// Jobs a lane's channel holds before [`Lane::send`] waits.
pub const LANE_CAPACITY: usize = 1024;
/// Most jobs one drained batch takes.
pub const MAX_BATCH_JOBS: usize = 4096;
/// The REST tape lane's window (module doc, "The tape lane's window").
pub const TAPE_COMMIT_WINDOW: Duration = Duration::from_secs(10);
/// How often a windowed lane looks for an urgent job or a close while it
/// waits.
const WINDOW_POLL: Duration = Duration::from_millis(50);

/// Counters of one lane, shared by its thread and the loop.
#[derive(Debug, Default)]
pub struct LaneStats {
    batches: AtomicU64,
    jobs: AtomicU64,
    last_batch_jobs: AtomicU64,
    last_commit_us: AtomicU64,
    max_commit_us: AtomicU64,
    backpressure_waits: AtomicU64,
    backpressure_wait_us: AtomicU64,
    /// Rows committed, by the lane's own slots ([`SLOT_BARS`] …).
    rows: [AtomicU64; 4],
    fault: Mutex<Option<StreamError>>,
}

/// Row slot: a lane's main dataset (S1 bars, books, `bars_rest`, VI …).
pub const SLOT_BARS: usize = 0;
/// Row slot: the REST tape's extended-session minutes.
pub const SLOT_EXT: usize = 1;
/// Row slot: the REST tape's books (on the quote lane).
pub const SLOT_TAPE_BOOKS: usize = 2;
/// Row slot: the REST tape's NXT minutes.
pub const SLOT_NXT: usize = 3;

impl LaneStats {
    /// Adds `rows` to slot `slot`.
    pub fn add_rows(&self, slot: usize, rows: u64) {
        if let Some(counter) = self.rows.get(slot) {
            counter.fetch_add(rows, Ordering::Relaxed);
        }
    }

    /// Rows committed in slot `slot`.
    pub fn rows(&self, slot: usize) -> u64 {
        self.rows
            .get(slot)
            .map_or(0, |counter| counter.load(Ordering::Relaxed))
    }

    fn take_fault(&self) -> Option<StreamError> {
        self.fault.lock().ok().and_then(|mut fault| fault.take())
    }
}

/// One lane's standing, as the collector's snapshot shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WriterView {
    /// The lane (`bars_s1`, `quotes`, `bars_rest`, …).
    pub name: &'static str,
    /// Jobs queued and not yet taken by the writer.
    pub queue_depth: usize,
    /// The channel's capacity ([`LANE_CAPACITY`]).
    pub queue_capacity: usize,
    /// Drained batches committed.
    pub batches_committed: u64,
    /// Jobs committed.
    pub jobs_committed: u64,
    /// Jobs the last batch coalesced.
    pub last_batch_jobs: u64,
    /// How long the last batch's commits took, ms.
    pub last_commit_ms: u64,
    /// The longest batch so far, ms.
    pub max_commit_ms: u64,
    /// Sends that found the channel full and waited.
    pub backpressure_waits: u64,
    /// Time the loop waited on a full channel, ms in total.
    pub backpressure_wait_ms: u64,
}

/// What a lane's thread does with one drained batch.
pub trait LaneWriter: Send + 'static {
    /// One handed-over piece of work.
    type Job: Send + 'static;

    /// Commits `jobs` (queue order), coalescing where the writer allows, and
    /// adds the rows committed to `stats`.
    ///
    /// # Errors
    ///
    /// The writer's: fatal to the lane and to the window.
    fn commit_batch(&mut self, jobs: Vec<Self::Job>, stats: &LaneStats) -> Result<(), StreamError>;

    /// Whether `job` ends a windowed lane's wait ([`Lane::spawn_windowed`]): a
    /// reader on a protective path takes the commit cycle as its latency.
    /// Without a window nothing waits.
    fn urgent(_job: &Self::Job) -> bool {
        false
    }
}

/// A writer thread and the bounded channel that feeds it.
pub struct Lane<J: Send + 'static> {
    name: &'static str,
    sender: Option<mpsc::Sender<J>>,
    thread: Option<std::thread::JoinHandle<()>>,
    stats: Arc<LaneStats>,
}

impl<J: Send + 'static> std::fmt::Debug for Lane<J> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lane").field("name", &self.name).finish()
    }
}

impl<J: Send + 'static> Lane<J> {
    /// Starts `writer` on a thread of its own. A failure is stored and its
    /// lane's name sent on `faults`.
    ///
    /// # Errors
    ///
    /// The thread could not be started.
    pub fn spawn<W: LaneWriter<Job = J>>(
        name: &'static str,
        writer: W,
        capacity: usize,
        faults: mpsc::UnboundedSender<&'static str>,
    ) -> Result<Lane<J>, StreamError> {
        Lane::spawn_windowed(name, writer, capacity, Duration::ZERO, faults)
    }

    /// [`Lane::spawn`] with a window (module doc, "The tape lane's window"):
    /// a batch starts at least `window` after the previous one started,
    /// gathering what is handed over meanwhile — unless a job is urgent
    /// ([`LaneWriter::urgent`]), the batch is full ([`MAX_BATCH_JOBS`]) or the
    /// lane is closing, any of which commits at once. `Duration::ZERO` is
    /// [`Lane::spawn`].
    ///
    /// # Errors
    ///
    /// The thread could not be started.
    pub fn spawn_windowed<W: LaneWriter<Job = J>>(
        name: &'static str,
        writer: W,
        capacity: usize,
        window: Duration,
        faults: mpsc::UnboundedSender<&'static str>,
    ) -> Result<Lane<J>, StreamError> {
        let (sender, receiver) = mpsc::channel::<J>(capacity.max(1));
        let stats = Arc::new(LaneStats::default());
        let thread_stats = Arc::clone(&stats);
        let thread = std::thread::Builder::new()
            .name(format!("commit-{name}"))
            .spawn(move || run_lane(name, writer, receiver, window, &thread_stats, &faults))
            .map_err(|error| StreamError::Io {
                path: format!("<commit lane {name}>"),
                kind: error.kind().to_string(),
            })?;
        Ok(Lane {
            name,
            sender: Some(sender),
            thread: Some(thread),
            stats,
        })
    }

    /// The lane's name.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The lane's counters.
    pub fn stats(&self) -> &LaneStats {
        &self.stats
    }

    /// Hands `job` to the writer. Never drops it: a full channel waits (counted
    /// and timed).
    ///
    /// # Errors
    ///
    /// The writer failed (its error), or the lane is closed.
    pub async fn send(&self, job: J) -> Result<(), StreamError> {
        let Some(sender) = &self.sender else {
            return Err(self.stopped());
        };
        match sender.try_send(job) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(job)) => {
                let started = Instant::now();
                let sent = sender.send(job).await;
                self.stats
                    .backpressure_waits
                    .fetch_add(1, Ordering::Relaxed);
                self.stats
                    .backpressure_wait_us
                    .fetch_add(micros(started), Ordering::Relaxed);
                sent.map_err(|_| self.stopped())
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(self.stopped()),
        }
    }

    /// The writer's stored failure, or a lane that stopped without one.
    fn stopped(&self) -> StreamError {
        self.stats
            .take_fault()
            .unwrap_or_else(|| StreamError::Config {
                field: "commit lane",
                reason: format!("{} writer stopped", self.name),
            })
    }

    /// The writer's stored failure, once — what the fault channel announced.
    pub fn take_fault(&self) -> Option<StreamError> {
        self.stats.take_fault()
    }

    /// The lane's standing.
    pub fn view(&self) -> WriterView {
        let stats = &self.stats;
        let (depth, capacity) = self.sender.as_ref().map_or((0, 0), |sender| {
            (
                sender.max_capacity().saturating_sub(sender.capacity()),
                sender.max_capacity(),
            )
        });
        WriterView {
            name: self.name,
            queue_depth: depth,
            queue_capacity: capacity,
            batches_committed: stats.batches.load(Ordering::Relaxed),
            jobs_committed: stats.jobs.load(Ordering::Relaxed),
            last_batch_jobs: stats.last_batch_jobs.load(Ordering::Relaxed),
            last_commit_ms: stats.last_commit_us.load(Ordering::Relaxed) / 1000,
            max_commit_ms: stats.max_commit_us.load(Ordering::Relaxed) / 1000,
            backpressure_waits: stats.backpressure_waits.load(Ordering::Relaxed),
            backpressure_wait_ms: stats.backpressure_wait_us.load(Ordering::Relaxed) / 1000,
        }
    }

    /// Closes the channel, lets the writer commit everything queued, and
    /// joins it; the counters stay readable. Blocks: call it off the reactor
    /// (`block_in_place`). A second close is nothing.
    ///
    /// # Errors
    ///
    /// The writer's failure, or a writer thread that panicked.
    pub fn close(&mut self) -> Result<(), StreamError> {
        self.finish()
    }

    fn finish(&mut self) -> Result<(), StreamError> {
        drop(self.sender.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            return Err(StreamError::Config {
                field: "commit lane",
                reason: format!("{} writer panicked", self.name),
            });
        }
        match self.stats.take_fault() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl<J: Send + 'static> Drop for Lane<J> {
    /// An early return still commits what was handed over (the window's flush
    /// guarantee), then joins.
    fn drop(&mut self) {
        if self.thread.is_some()
            && let Err(error) = self.finish()
        {
            tracing::error!(
                lane = self.name,
                code = error.code(),
                "commit lane: {error}"
            );
        }
    }
}

fn micros(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX)
}

/// Takes what is queued into `jobs`, up to [`MAX_BATCH_JOBS`] in all, noting
/// an urgent one. `true` once the channel is closed and drained.
fn drain<W: LaneWriter>(
    receiver: &mut mpsc::Receiver<W::Job>,
    jobs: &mut Vec<W::Job>,
    urgent: &mut bool,
) -> bool {
    while jobs.len() < MAX_BATCH_JOBS {
        match receiver.try_recv() {
            Ok(job) => {
                *urgent |= W::urgent(&job);
                jobs.push(job);
            }
            Err(mpsc::error::TryRecvError::Empty) => return false,
            Err(mpsc::error::TryRecvError::Disconnected) => return true,
        }
    }
    false
}

fn run_lane<W: LaneWriter>(
    name: &'static str,
    mut writer: W,
    mut receiver: mpsc::Receiver<W::Job>,
    window: Duration,
    stats: &LaneStats,
    faults: &mpsc::UnboundedSender<&'static str>,
) {
    let mut last_started: Option<Instant> = None;
    while let Some(first) = receiver.blocking_recv() {
        let mut urgent = W::urgent(&first);
        let mut jobs = vec![first];
        let mut closed = drain::<W>(&mut receiver, &mut jobs, &mut urgent);
        // The window (module doc): wait out the rest of it since the previous
        // batch started, gathering, unless something must go now.
        if let Some(due) = last_started.and_then(|at| at.checked_add(window)) {
            while !urgent && !closed && jobs.len() < MAX_BATCH_JOBS {
                let Some(left) = due
                    .checked_duration_since(Instant::now())
                    .filter(|left| !left.is_zero())
                else {
                    break;
                };
                std::thread::sleep(left.min(WINDOW_POLL));
                closed = drain::<W>(&mut receiver, &mut jobs, &mut urgent);
            }
        }
        let count = jobs.len() as u64;
        let started = Instant::now();
        last_started = Some(started);
        match writer.commit_batch(jobs, stats) {
            Ok(()) => {
                let took = micros(started);
                stats.batches.fetch_add(1, Ordering::Relaxed);
                stats.jobs.fetch_add(count, Ordering::Relaxed);
                stats.last_batch_jobs.store(count, Ordering::Relaxed);
                stats.last_commit_us.store(took, Ordering::Relaxed);
                stats.max_commit_us.fetch_max(took, Ordering::Relaxed);
            }
            Err(error) => {
                tracing::error!(
                    lane = name,
                    code = error.code(),
                    "commit lane failed; the window ends: {error}"
                );
                if let Ok(mut fault) = stats.fault.lock() {
                    *fault = Some(error);
                }
                // Closed before the fault is announced: a send that races it
                // fails rather than queue behind a dead writer.
                receiver.close();
                let _ = faults.send(name);
                return;
            }
        }
    }
}

// ── coalescing ────────────────────────────────────────────────────────────────

/// A unit of one partition's new rows that another of the same partition can
/// be appended to (module doc, "Coalescing is sequential commits, fewer times").
pub trait PartitionUnit {
    /// Its partition.
    fn partition(&self) -> &str;
    /// Its rows.
    fn row_count(&self) -> usize;
    /// Appends `later`'s rows after its own and unions the provenance.
    fn absorb(&mut self, later: Self);
}

macro_rules! partition_unit {
    ($unit:ty) => {
        impl PartitionUnit for $unit {
            fn partition(&self) -> &str {
                &self.partition
            }
            fn row_count(&self) -> usize {
                self.rows.len()
            }
            fn absorb(&mut self, later: Self) {
                self.rows.extend(later.rows);
                self.source_revisions.extend(later.source_revisions);
                self.source_revisions.sort();
                self.source_revisions.dedup();
            }
        }
    };
}

partition_unit!(CommitUnit);
partition_unit!(QuoteCommitUnit);
partition_unit!(FlowCommitUnit);
partition_unit!(LargePrintCommitUnit);

/// The REST tape's coverage statements: `RestCoverageWriter::commit` takes a
/// unit's statements one by one against the partition's held state, so the
/// concatenation in queue order numbers every revision as the sequence of
/// commits would.
impl PartitionUnit for RestCoverageUnit {
    fn partition(&self) -> &str {
        &self.partition
    }
    fn row_count(&self) -> usize {
        self.statements.len()
    }
    fn absorb(&mut self, later: Self) {
        self.statements.extend(later.statements);
    }
}

/// One unit per partition, in the order each partition first appears, rows in
/// queue order.
pub fn coalesce<U: PartitionUnit>(units: impl IntoIterator<Item = U>) -> Vec<U> {
    let mut out: Vec<U> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for unit in units {
        if let Some(&index) = at.get(unit.partition()) {
            out[index].absorb(unit);
        } else {
            at.insert(unit.partition().to_string(), out.len());
            out.push(unit);
        }
    }
    out
}

fn rows_of<U: PartitionUnit>(units: &[U]) -> u64 {
    units.iter().map(|unit| unit.row_count() as u64).sum()
}

// ── the window's lanes ────────────────────────────────────────────────────────

/// Work for the socket's lane: `S1` bars and the socket's coverage
/// (`crate::coverage`), which is committed after the bars queued before it.
#[derive(Debug)]
pub enum SocketJob {
    /// Due bar units (`Pipeline::take_ready`).
    Bars(Vec<CommitUnit>),
    /// The coverage tracker's rows at `now_ns`.
    Coverage {
        /// The rows.
        rows: Vec<CoverageRow>,
        /// The pipeline's buckets.
        buckets: u16,
        /// The commit instant.
        now_ns: i64,
    },
}

/// The socket lane's writers.
#[derive(Debug)]
pub struct SocketWriter {
    /// `bars` S1.
    pub bars: LakeWriter,
    /// `stream_coverage`.
    pub coverage: CoverageWriter,
    /// The window's market.
    pub market: MarketId,
    /// The window's date.
    pub date_iso: String,
}

impl LaneWriter for SocketWriter {
    type Job = SocketJob;

    fn commit_batch(&mut self, jobs: Vec<SocketJob>, stats: &LaneStats) -> Result<(), StreamError> {
        let mut bars = Vec::new();
        let mut coverage = Vec::new();
        for job in jobs {
            match job {
                SocketJob::Bars(units) => bars.extend(units),
                SocketJob::Coverage {
                    rows,
                    buckets,
                    now_ns,
                } => coverage.push((rows, buckets, now_ns)),
            }
        }
        for unit in coalesce(bars) {
            self.bars.commit(&unit)?;
            stats.add_rows(SLOT_BARS, unit.rows.len() as u64);
        }
        for (rows, buckets, now_ns) in coverage {
            self.coverage
                .commit(self.market, &self.date_iso, buckets, &rows, now_ns)?;
        }
        Ok(())
    }
}

/// Work for the quote lane: the socket's books, flow and large prints, and the
/// REST tape's books — one `QuoteWriter` for both feeds.
#[derive(Debug)]
pub enum QuoteJob {
    /// The socket's end-of-second books.
    Quotes(Vec<QuoteCommitUnit>),
    /// The REST tape's books.
    TapeBooks(Vec<QuoteCommitUnit>),
    /// Closed trade-flow seconds.
    Flow(Vec<FlowCommitUnit>),
    /// Large prints.
    Large(Vec<LargePrintCommitUnit>),
}

impl LaneWriter for QuoteWriter {
    type Job = QuoteJob;

    fn commit_batch(&mut self, jobs: Vec<QuoteJob>, stats: &LaneStats) -> Result<(), StreamError> {
        let (mut quotes, mut flow, mut large) = (Vec::new(), Vec::new(), Vec::new());
        let (mut socket_rows, mut tape_rows) = (0_u64, 0_u64);
        for job in jobs {
            match job {
                QuoteJob::Quotes(units) => {
                    socket_rows += rows_of(&units);
                    quotes.extend(units);
                }
                QuoteJob::TapeBooks(units) => {
                    tape_rows += rows_of(&units);
                    quotes.extend(units);
                }
                QuoteJob::Flow(units) => flow.extend(units),
                QuoteJob::Large(units) => large.extend(units),
            }
        }
        for unit in coalesce(quotes) {
            self.commit(&unit)?;
        }
        stats.add_rows(SLOT_BARS, socket_rows);
        stats.add_rows(SLOT_TAPE_BOOKS, tape_rows);
        for unit in coalesce(flow) {
            self.flow_mut().commit(&unit)?;
        }
        for unit in coalesce(large) {
            self.large_mut().commit(&unit)?;
        }
        Ok(())
    }
}

/// The REST tape lane's writers (`crate::tape`): its minutes and what it
/// received, committed after them. Its books go to the quote lane.
#[derive(Debug)]
pub struct TapeWriter {
    /// `bars_rest`.
    pub bars: LakeWriter,
    /// `bars_rest_ext`.
    pub ext_bars: LakeWriter,
    /// `bars_nxt` (KR windows).
    pub nxt_bars: Option<LakeWriter>,
    /// `bars_rest_coverage`.
    pub coverage: RestCoverageWriter,
    /// `open_auction` (KR windows: the opening call's expected prices, `crate::open_auction`).
    pub open_auction: Option<crate::open_auction::OpenAuctionWriter>,
}

impl LaneWriter for TapeWriter {
    /// A tape batch without its books.
    type Job = TapeBatch;

    fn commit_batch(&mut self, jobs: Vec<TapeBatch>, stats: &LaneStats) -> Result<(), StreamError> {
        let (mut bars, mut ext, mut nxt, mut coverage, mut open_auction) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for batch in jobs {
            bars.extend(batch.bars);
            ext.extend(batch.ext_bars);
            nxt.extend(batch.nxt_bars);
            coverage.extend(batch.coverage);
            open_auction.extend(batch.open_auction);
        }
        // The opening call's expected prices first: the 08:55 check reads them (FIX-1025 D4).
        match self.open_auction.as_mut() {
            Some(writer) => {
                for unit in &open_auction {
                    writer.commit(unit)?;
                }
            }
            None if !open_auction.is_empty() => {
                tracing::info!(
                    rows = open_auction.iter().map(|unit| unit.rows()).sum::<usize>(),
                    what = "open auction expected prices",
                    "no writer: not committed"
                );
            }
            None => {}
        }
        for unit in coalesce(bars) {
            self.bars.commit(&unit)?;
            stats.add_rows(SLOT_BARS, unit.rows.len() as u64);
        }
        for unit in coalesce(ext) {
            self.ext_bars.commit(&unit)?;
            stats.add_rows(SLOT_EXT, unit.rows.len() as u64);
        }
        match self.nxt_bars.as_mut() {
            Some(writer) => {
                for unit in coalesce(nxt) {
                    writer.commit(&unit)?;
                    stats.add_rows(SLOT_NXT, unit.rows.len() as u64);
                }
            }
            None if !nxt.is_empty() => {
                tracing::info!(
                    rows = rows_of(&nxt),
                    what = "REST NXT minute bars",
                    "no writer: not committed"
                );
            }
            None => {}
        }
        // After every bar of the batch: coverage never vouches ahead of them.
        // One commit per partition, like the bars (it was one per poll).
        for unit in &coalesce(coverage) {
            self.coverage.commit(unit)?;
        }
        Ok(())
    }

    /// The extended-session minutes and the opening call's expected prices
    /// are read on protective paths with the commit cycle as their latency
    /// (module doc, "The tape lane's window").
    fn urgent(job: &TapeBatch) -> bool {
        !job.ext_bars.is_empty() || !job.nxt_bars.is_empty() || !job.open_auction.is_empty()
    }
}

/// A writer whose units are committed one by one, in order (the low-rate
/// polls: VI, rankings, industry indexes, intraday investors).
pub struct EachUnit<W, U> {
    writer: W,
    commit: fn(&mut W, &U) -> Result<u64, StreamError>,
}

impl<W, U> EachUnit<W, U> {
    /// `writer`, committing each unit with `commit` (which returns its rows).
    pub fn new(writer: W, commit: fn(&mut W, &U) -> Result<u64, StreamError>) -> Self {
        EachUnit { writer, commit }
    }
}

impl<W: Send + 'static, U: Send + 'static> LaneWriter for EachUnit<W, U> {
    type Job = Vec<U>;

    fn commit_batch(&mut self, jobs: Vec<Vec<U>>, stats: &LaneStats) -> Result<(), StreamError> {
        for unit in jobs.iter().flatten() {
            let rows = (self.commit)(&mut self.writer, unit)?;
            stats.add_rows(SLOT_BARS, rows);
        }
        Ok(())
    }
}

/// [`EachUnit`] over the VI writer.
pub fn vi_lane_writer(writer: ViWriter) -> EachUnit<ViWriter, ViCommitUnit> {
    EachUnit::new(writer, |writer, unit| {
        writer.commit(unit)?;
        Ok(unit.rows.len() as u64)
    })
}

/// [`EachUnit`] over the ranking writer.
pub fn rank_lane_writer(writer: RankWriter) -> EachUnit<RankWriter, RankCommitUnit> {
    EachUnit::new(writer, |writer, unit| {
        writer.commit(unit)?;
        Ok(unit.rows.len() as u64)
    })
}

/// [`EachUnit`] over the industry index writer.
pub fn sector_index_lane_writer(
    writer: SectorIndexWriter,
) -> EachUnit<SectorIndexWriter, SectorIndexCommitUnit> {
    EachUnit::new(writer, |writer, unit| {
        writer.commit(unit)?;
        Ok(unit.rows.len() as u64)
    })
}

/// [`EachUnit`] over the intraday investor writer.
pub fn investor_lane_writer(
    writer: InvestorIntradayWriter,
) -> EachUnit<InvestorIntradayWriter, InvestorCommitUnit> {
    EachUnit::new(writer, |writer, unit| {
        writer.commit(unit)?;
        Ok(unit.rows.len() as u64)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc as std_mpsc;
    use std::time::Duration;

    /// Records every batch; blocks its first batch until the gate opens; fails
    /// on a job equal to `fail_on`.
    struct Fake {
        batches: std_mpsc::Sender<Vec<u32>>,
        gate: Option<std_mpsc::Receiver<()>>,
        fail_on: Option<u32>,
    }

    impl LaneWriter for Fake {
        type Job = u32;

        fn commit_batch(&mut self, jobs: Vec<u32>, stats: &LaneStats) -> Result<(), StreamError> {
            if let Some(gate) = self.gate.take() {
                // A slow commit: held until the test opens the gate.
                let _ = gate.recv_timeout(Duration::from_secs(30));
            }
            if self.fail_on.is_some_and(|bad| jobs.contains(&bad)) {
                return Err(StreamError::BarRow {
                    reason: "disk said no".to_string(),
                });
            }
            let rows = jobs.len() as u64;
            let _ = self.batches.send(jobs);
            stats.add_rows(SLOT_BARS, rows);
            Ok(())
        }

        fn urgent(job: &u32) -> bool {
            *job >= URGENT
        }
    }

    /// A [`Fake`] job at or above this is urgent.
    const URGENT: u32 = 1_000;

    /// The lane, what it committed, the gate's opener, the fault channel.
    type FakeLane = (
        Lane<u32>,
        std_mpsc::Receiver<Vec<u32>>,
        Option<std_mpsc::Sender<()>>,
        mpsc::UnboundedReceiver<&'static str>,
    );

    fn fake(gated: bool, fail_on: Option<u32>, capacity: usize) -> FakeLane {
        fake_windowed(gated, fail_on, capacity, Duration::ZERO)
    }

    fn fake_windowed(
        gated: bool,
        fail_on: Option<u32>,
        capacity: usize,
        window: Duration,
    ) -> FakeLane {
        let (batches, seen) = std_mpsc::channel();
        let (open, gate) = std_mpsc::channel();
        let (faults, faulted) = mpsc::unbounded_channel();
        let lane = Lane::spawn_windowed(
            "fake",
            Fake {
                batches,
                gate: gated.then_some(gate),
                fail_on,
            },
            capacity,
            window,
            faults,
        )
        .expect("lane");
        (lane, seen, gated.then_some(open), faulted)
    }

    /// The next batch the writer committed, waiting at most 10 s for it.
    fn next_batch(seen: &std_mpsc::Receiver<Vec<u32>>) -> Vec<u32> {
        tokio::task::block_in_place(|| seen.recv_timeout(Duration::from_secs(10)))
            .expect("a batch within 10 s")
    }

    /// (e) The tape lane's window: the first batch goes at once; what is
    /// handed over within the window after it is gathered and committed as one
    /// batch, not before the window has run out.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_windowed_lane_gathers_what_comes_within_its_window() {
        // Wide enough that a stall between the five hand-overs on a loaded
        // machine does not split them across two windows.
        let window = Duration::from_secs(2);
        let (mut lane, seen, _open, _faults) = fake_windowed(false, None, LANE_CAPACITY, window);
        let start = Instant::now();
        lane.send(0).await.expect("first");
        assert_eq!(next_batch(&seen), [0]);
        assert!(
            start.elapsed() < window,
            "the first batch waited: {:?}",
            start.elapsed()
        );
        for job in 1..=5 {
            lane.send(job).await.expect("handed over");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            next_batch(&seen),
            (1..=5).collect::<Vec<_>>(),
            "one batch for the window"
        );
        assert!(
            start.elapsed() >= window,
            "committed before the window ran out: {:?}",
            start.elapsed()
        );
        tokio::task::block_in_place(|| lane.close()).expect("close");
        assert_eq!(lane.view().batches_committed, 2);
    }

    /// (f) An urgent job ends the wait at once, with what was gathered
    /// before it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_urgent_job_ends_the_window_at_once() {
        let window = Duration::from_secs(60);
        let (mut lane, seen, _open, _faults) = fake_windowed(false, None, LANE_CAPACITY, window);
        lane.send(0).await.expect("first");
        assert_eq!(next_batch(&seen), [0]);
        let start = Instant::now();
        lane.send(1).await.expect("gathered");
        lane.send(URGENT).await.expect("urgent");
        assert_eq!(next_batch(&seen), [1, URGENT]);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the urgent job waited: {:?}",
            start.elapsed()
        );
        tokio::task::block_in_place(|| lane.close()).expect("close");
    }

    /// (g) A close inside the window commits what was gathered at once: a
    /// stop or a window's end never waits it out, and loses nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn closing_ends_the_window_at_once() {
        let window = Duration::from_secs(60);
        let (mut lane, seen, _open, _faults) = fake_windowed(false, None, LANE_CAPACITY, window);
        lane.send(0).await.expect("first");
        assert_eq!(next_batch(&seen), [0]);
        lane.send(1).await.expect("gathered");
        lane.send(2).await.expect("gathered");
        let start = Instant::now();
        tokio::task::block_in_place(|| lane.close()).expect("close");
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the close waited: {:?}",
            start.elapsed()
        );
        assert_eq!(seen.try_iter().flatten().collect::<Vec<_>>(), [1, 2]);
    }

    /// (a) A writer stuck in a commit does not hold up the hand-over: the loop
    /// keeps forwarding while the commit sleeps.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_slow_writer_does_not_block_the_hand_over() {
        let (mut lane, seen, open, _faults) = fake(true, None, LANE_CAPACITY);
        lane.send(0).await.expect("first");
        tokio::time::sleep(Duration::from_millis(50)).await;
        // The writer now sits in its first batch, gated.
        let started = Instant::now();
        for job in 1..=200 {
            lane.send(job)
                .await
                .expect("hand-over while the writer is busy");
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "200 hand-overs took {:?} behind a stuck commit",
            started.elapsed()
        );
        assert_eq!(lane.view().backpressure_waits, 0);
        assert!(lane.view().queue_depth > 0, "the jobs wait in the queue");
        assert_eq!(lane.stats().rows(SLOT_BARS), 0, "nothing committed yet");
        drop(open);
        tokio::task::block_in_place(|| lane.close()).expect("close");
        assert_eq!(lane.stats().rows(SLOT_BARS), 201);
        let committed: Vec<u32> = seen.try_iter().flatten().collect();
        assert_eq!(committed, (0..=200).collect::<Vec<_>>(), "queue order kept");
    }

    /// (b) A writer failure is fatal: it is announced on the fault channel, the
    /// next hand-over returns it, and nothing after it is committed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_writer_failure_is_fatal() {
        let (mut lane, seen, _open, mut faults) = fake(false, Some(7), LANE_CAPACITY);
        for job in 0..7 {
            lane.send(job).await.expect("before the failure");
        }
        // The seven committed first, so the failing job is a batch of its own.
        let deadline = Instant::now() + Duration::from_secs(10);
        while lane.stats().rows(SLOT_BARS) < 7 {
            assert!(Instant::now() < deadline, "the first seven never committed");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(seen.try_iter().flatten().count(), 7);
        lane.send(7).await.expect("handed over");
        let name = tokio::time::timeout(Duration::from_secs(10), faults.recv())
            .await
            .expect("announced")
            .expect("a fault");
        assert_eq!(name, "fake");
        let error = lane.send(8).await.expect_err("a dead lane refuses work");
        assert_eq!(error.code(), "BAR_ROW", "{error}");
        assert_eq!(
            seen.try_iter().count(),
            0,
            "nothing committed from the failing batch on"
        );
        let closed = tokio::task::block_in_place(|| lane.close());
        // The stored error went to the send; close reports no second one.
        assert!(closed.is_ok(), "{closed:?}");
    }

    /// (c) A stop loses no rows: closing commits everything queued first.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn closing_flushes_what_is_queued() {
        let (mut lane, seen, open, _faults) = fake(true, None, LANE_CAPACITY);
        for job in 0..50 {
            lane.send(job).await.expect("queued");
        }
        drop(open);
        tokio::task::block_in_place(|| lane.close()).expect("close");
        let committed: Vec<u32> = seen.try_iter().flatten().collect();
        assert_eq!(committed, (0..50).collect::<Vec<_>>());
    }

    /// A lane dropped on an early return flushes too.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropping_a_lane_flushes_what_is_queued() {
        let (lane, seen, open, _faults) = fake(true, None, LANE_CAPACITY);
        for job in 0..20 {
            lane.send(job).await.expect("queued");
        }
        drop(open);
        tokio::task::block_in_place(|| drop(lane));
        assert_eq!(seen.try_iter().flatten().count(), 20);
    }

    /// A full channel waits (never drops) and the wait is counted.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_full_channel_waits_and_is_counted() {
        let (mut lane, seen, open, _faults) = fake(true, None, 4);
        lane.send(0).await.expect("first");
        tokio::time::sleep(Duration::from_millis(50)).await;
        for job in 1..=4 {
            lane.send(job).await.expect("fills the channel");
        }
        let opener = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(open);
        });
        lane.send(5).await.expect("waits, then goes");
        opener.join().expect("opener");
        assert_eq!(lane.view().backpressure_waits, 1);
        tokio::task::block_in_place(|| lane.close()).expect("close");
        assert_eq!(seen.try_iter().flatten().count(), 6);
    }

    /// (d) Units queued behind a busy writer reach it as one drained batch.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn queued_jobs_arrive_as_one_batch() {
        let (mut lane, seen, open, _faults) = fake(true, None, LANE_CAPACITY);
        lane.send(0).await.expect("first");
        tokio::time::sleep(Duration::from_millis(50)).await;
        for job in 1..=9 {
            lane.send(job).await.expect("queued");
        }
        drop(open);
        tokio::task::block_in_place(|| lane.close()).expect("close");
        let batches: Vec<Vec<u32>> = seen.try_iter().collect();
        assert_eq!(batches, vec![vec![0], (1..=9).collect::<Vec<_>>()]);
    }

    const SECOND: i64 = 1_000_000_000;
    /// 09:30 KST of 2026-10-22, epoch ns.
    const OPEN_NS: i64 = 1_792_629_000 * SECOND;
    const RAW: &str = "id-scheme:raw";

    fn bar(instrument: &str, ts_ns: i64) -> crate::pipeline::BarRow {
        crate::pipeline::BarRow {
            instrument_id: instrument.to_string(),
            market: "KR".to_string(),
            ts_ns,
            open: 70_000,
            high: 70_100,
            low: 69_900,
            close: 70_000,
            price_scale: 0,
            volume: 10,
            turnover: Some(700_000),
            pit_available_at_ns: ts_ns + SECOND,
            quality: "HEALTHY".to_string(),
            source_id: crate::pipeline::SOURCE_ID.to_string(),
            revision: 0,
            ingested_at_ns: Some(ts_ns + SECOND),
        }
    }

    fn s1_partition(instrument: &str) -> String {
        let domain = stock_domain::lake::bars_partition_bucketed(
            MarketId::Kr,
            stock_domain::arrow_schema::Timeframe::S1,
            "2026-10-22",
            instrument,
            stock_domain::lake::INTRADAY_DEFAULT_BUCKETS,
        )
        .expect("partition");
        stock_lake::layout::from_domain_partition(crate::pipeline::BARS_DATASET, &domain)
            .expect("lake partition")
    }

    /// (d) Coalescing commits the union of the units of one partition once:
    /// one generation, every row, provenance unioned — the same rows the
    /// sequence of commits leaves.
    #[test]
    fn coalescing_commits_the_union_once() {
        let root = std::env::temp_dir().join(format!(
            "stock-stream-tests/commit-lane-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&root).expect("temp root");
        let partition = s1_partition("005930");
        let other = (0..200)
            .map(|n| format!("{n:06}"))
            .map(|code| (s1_partition(&code), code))
            .find(|(candidate, _)| *candidate != partition)
            .expect("another bucket");
        let unit = |partition: &str, rows: Vec<crate::pipeline::BarRow>, feed: &str| CommitUnit {
            partition: partition.to_string(),
            rows,
            source_revisions: vec![feed.to_string(), RAW.to_string()],
        };
        let units = vec![
            unit(
                &partition,
                vec![bar("005930", OPEN_NS)],
                "kis-ws:H0STCNT0:2026-10-22",
            ),
            unit(
                &other.0,
                vec![bar(&other.1, OPEN_NS)],
                "kis-ws:H0STCNT0:2026-10-22",
            ),
            unit(
                &partition,
                vec![bar("005930", OPEN_NS + SECOND)],
                "kis-ws:H0STCNT0:2026-10-22",
            ),
            unit(
                &partition,
                vec![bar("005930", OPEN_NS + 2 * SECOND)],
                "kis-ws:H0UNCNT0:2026-10-22",
            ),
        ];
        let merged = coalesce(units);
        assert_eq!(merged.len(), 2, "one unit per partition");
        assert_eq!(merged[0].partition, partition, "first-seen order");
        assert_eq!(
            merged[0]
                .rows
                .iter()
                .map(|row| row.ts_ns)
                .collect::<Vec<_>>(),
            [OPEN_NS, OPEN_NS + SECOND, OPEN_NS + 2 * SECOND],
            "rows in queue order"
        );
        assert_eq!(
            merged[0].source_revisions,
            [
                RAW,
                "kis-ws:H0STCNT0:2026-10-22",
                "kis-ws:H0UNCNT0:2026-10-22"
            ]
        );
        let mut writer = LakeWriter::new(root.clone(), "commit-lane-test");
        let manifest = writer.commit(&merged[0]).expect("commit");
        assert_eq!(manifest.generation(), 1, "one generation for three units");
        assert_eq!(writer.rows_held(&partition), 3, "the union");
        let read = crate::pipeline::read_committed_bars(&root, &partition)
            .expect("read back")
            .expect("committed");
        assert_eq!(read.generation, 1);
        assert_eq!(read.rows.len(), 3, "the generation holds every row");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "stock-stream-tests/{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&root).expect("temp root");
        root
    }

    fn tape_writer(root: &std::path::Path) -> TapeWriter {
        use stock_domain::arrow_schema::Timeframe;
        TapeWriter {
            bars: LakeWriter::for_dataset(
                root,
                "commit-lane-test",
                crate::tape::TAPE_DATASET,
                Timeframe::M1,
            ),
            ext_bars: LakeWriter::for_dataset(
                root,
                "commit-lane-test",
                crate::tape::TAPE_EXT_DATASET,
                Timeframe::M1,
            ),
            nxt_bars: None,
            coverage: RestCoverageWriter::new(root, "commit-lane-test"),
            open_auction: None,
        }
    }

    /// One poll's coverage statement, as a tape batch.
    fn coverage_batch(partition: &str, minute: i64) -> TapeBatch {
        let through = OPEN_NS + minute * 60 * SECOND;
        TapeBatch {
            coverage: vec![RestCoverageUnit {
                partition: partition.to_string(),
                statements: vec![crate::rest_coverage::RestCoverage {
                    instrument_id: "005930".to_string(),
                    market: "KR".to_string(),
                    through_end_ns: through,
                    received_ns: through + 2 * SECOND,
                }],
            }],
            ..TapeBatch::default()
        }
    }

    /// (h) The tape lane commits the coverage of one partition once per batch
    /// (it committed once per poll): the rows and revisions are those the
    /// sequence of commits leaves, in one generation instead of three. Only a
    /// batch with extended-session minutes, NXT minutes or opening-call prices
    /// ends the window.
    #[test]
    fn the_tape_lane_coalesces_coverage_and_hurries_only_protective_reads() {
        let partition = crate::rest_coverage::rest_coverage_partition(
            MarketId::Kr,
            "2026-10-22",
            "005930",
            stock_domain::lake::INTRADAY_DEFAULT_BUCKETS,
        )
        .expect("partition");
        let batches = || (1..=3).map(|minute| coverage_batch(&partition, minute));

        let coalesced_root = temp_root("tape-coverage-once");
        let mut once = tape_writer(&coalesced_root);
        once.commit_batch(batches().collect(), &LaneStats::default())
            .expect("one batch");
        let sequence_root = temp_root("tape-coverage-each");
        let mut each = tape_writer(&sequence_root);
        for batch in batches() {
            each.commit_batch(vec![batch], &LaneStats::default())
                .expect("a batch each");
        }
        let read = |root: &std::path::Path| {
            crate::rest_coverage::read_committed_rest_coverage(root, &partition)
                .expect("reads")
                .expect("committed")
        };
        let (once_generation, once_rows) = read(&coalesced_root);
        let (each_generation, each_rows) = read(&sequence_root);
        assert_eq!((once_generation, each_generation), (1, 3));
        assert_eq!(once_rows, each_rows, "the same statements and revisions");
        assert_eq!(
            once_rows.iter().map(|row| row.revision).collect::<Vec<_>>(),
            [0, 1, 2]
        );

        assert!(!TapeWriter::urgent(&coverage_batch(&partition, 1)));
        let regular = TapeBatch {
            bars: vec![CommitUnit {
                partition: partition.clone(),
                rows: vec![bar("005930", OPEN_NS)],
                source_revisions: vec![RAW.to_string()],
            }],
            ..TapeBatch::default()
        };
        assert!(!TapeWriter::urgent(&regular), "regular minutes wait");
        let extended = TapeBatch {
            ext_bars: regular.bars.clone(),
            ..TapeBatch::default()
        };
        assert!(TapeWriter::urgent(&extended), "extended-session minutes go");
        let nxt = TapeBatch {
            nxt_bars: regular.bars.clone(),
            ..TapeBatch::default()
        };
        assert!(TapeWriter::urgent(&nxt), "NXT minutes go");
        let _ = std::fs::remove_dir_all(&coalesced_root);
        let _ = std::fs::remove_dir_all(&sequence_root);
    }
}
