//! Garbage collection of the collector's own streaming partitions.
//!
//! The collector commits every intraday partition it writes as a **snapshot
//! generation** — the whole day of that bucket so far — every
//! [`crate::pipeline::DEFAULT_BATCH_INTERVAL_NS`] (5 s) or 512 rows from the
//! socket, at most every [`crate::commit_lane::TAPE_COMMIT_WINDOW`] (10 s)
//! from the REST tape. That is
//! the lake's design (`stock_lake` module doc) and readers depend on it: a
//! reader resolves `CURRENT` and reads one self-contained generation. What was
//! missing is the other half, `stock_lake::compaction::gc`: superseded
//! generations stayed on disk forever. Measured 2026-10-07 on the canonical
//! lake: KR `quotes` 2026-10-06 = 21,000 generations, 5.2 GB beside a 2.3 MB
//! current day; about 34 GB over the five collector datasets in eight sessions,
//! growing quadratically with the day's length.
//!
//! # Which partitions
//!
//! Exactly the ones the collector writes ([`STREAM_DATASETS`]), and only below
//! `market=<M>/tf=<TF>/date=<D>/bucket=<NN>`. `bars` is written by the
//! collector at `tf=S1` **only**; its `tf=M1` and `tf=D1` partitions belong to
//! the provider history (`stockbot_io`), whose earlier generations are read on
//! purpose (`stock-host` `regular_sessions.rs` reads the generation current at
//! the open, `lake_intraday.rs` reads a given generation). Those are never
//! listed here.
//!
//! # What is kept
//!
//! `stock_lake::compaction::gc`'s rules, unchanged (`stock_lake::gc_plan`
//! selects by them) — `CURRENT`, anything newer (recovery's), the
//! price-basis lineage, unreadable manifests, and:
//!
//! * **reader grace** — a generation committed less than the dataset's grace
//!   ago, *or superseded* less than that ago (`GcLimits::superseded_grace_ns`).
//!   Every reader of these datasets is one-shot: it resolves `CURRENT`, reads
//!   that manifest, opens exactly its files (`stock_lake::reader`), and the
//!   runner's readers re-read when `CURRENT` moved
//!   (`pipeline::read_committed_bars_as_of`, three attempts;
//!   `stock-host` `composition/quotes.rs` re-decodes on a moved generation).
//!   A read takes milliseconds to a second; the floor is
//!   `stock_lake::DEFAULT_MIN_GRACE_NS` (60 s). Measuring from the
//!   supersession, not the commit, is what makes a quiet partition — one
//!   commit an hour, then two in a row — safe for a reader that resolved the
//!   old `CURRENT` just before.
//!
//! No pin is read (FIX-1025 B5): the runner journals nothing and registers no
//! trial, so no generation of these datasets is held for a run; the reader
//! grace is the whole rule, and `runtime.sqlite` is not opened. The
//! [`PinAuthority`] a pass is handed is not read.
//!
//! Quarantined output is evidence and is never collected here.
//!
//! # Retention (FIX-1025 D3, B11)
//!
//! The collector's disk is a transport, not an archive: each dataset keeps the
//! dated partitions its [`Retention`] names and every pass removes the rest
//! ([`retention_pass`]) — whole partitions, `CURRENT` first, under the
//! partition lock, so a reader finds an absent partition and never half of
//! one:
//!
//! | datasets | kept |
//! |---|---|
//! | `bars` S1, `quotes`, `trade_flow`, `trade_prints_large`, `open_auction` | the pass's own session date ([`Retention::Session`]): an earlier date goes at the next session's first pass |
//! | `bars_rest`, `bars_rest_ext`, `bars_nxt`, `bars_rest_coverage` (M1) | the newest [`M1_RETENTION_SESSIONS`] session dates ([`Retention::Sessions`]), the runner's intraday seed depth (`stock-host` `lake_intraday.rs` `MAX_SEED_SESSIONS`); `bars_rest_coverage` vouches for `bars_rest`'s minutes and is kept as long as they are (its reader, `stock-host` `rest_coverage.rs`, reads the session and the one before) |
//! | `vi_state`, `rank_snap`, `sector_index_snap`, `investor_intraday`, `stream_coverage` | every date ([`Retention::Kept`]): readers of earlier dates exist (`stock-analysis` mover capture reads `rank_snap`, the desk's intraday flow reads `investor_intraday` of any date) |
//!
//! A date after the pass's session date is never touched. The provider's
//! minute history (`bars` `tf=M1`) is not the collector's and is not listed
//! here (module doc, "Which partitions").
//!
//! # Tombstones
//!
//! gc renames a collected generation's manifest to
//! `_manifests/gen-<n>.json.tombstone` before deleting `gen-<n>/`. The only
//! reader is `stock_lake::recover`, which deletes `gen-<n>/` when gc died
//! between the rename and the deletion; readers follow `CURRENT`, commit
//! never reuses a number behind `CURRENT`, and the price-basis lineage reads
//! live manifests only (`stock_lake::compaction::plan_tombstone_purge`).
//!
//! A pass therefore removes each tombstone right after its generation's data
//! (`DeferredSweep::finish_removing_tombstones`): a collected generation
//! leaves no file. Until 2026-10-30 the tombstone stayed a day, one standing
//! file per commit — 5,490 in one US `quotes` bucket of the 10-29 session,
//! ≈ 270,000 for the KR day of 10-30 — and the post-session pass that was to purge an
//! earlier date's never ran after a restart (it is queued in memory, between
//! windows): `bars_rest` KR 10-27 still held 1,368 of its 1,371 on 10-30.
//!
//! What can still leave one is a crash between the data deletion and the
//! tombstone's removal, or a lake written before. Those are purged when the
//! generation is behind `CURRENT`, its `gen-<n>/` is gone (the recover case
//! is never touched) and the file is at least [`TOMBSTONE_PURGE_AGE_NS`] (one
//! day) old by its modification time, which a rename keeps: the manifest's
//! write, i.e. the generation's commit — by every pass of its date (before it
//! collects, so a dry run reports exactly what an apply purges) and by the
//! post-session pass for the market's earlier dates. [`tombstone_pass`] is
//! the same purge with any age, as a dry run or an apply, over any listed
//! partitions (`stock-stream --lake-gc --tombstones-only`).
//!
//! # Grace values
//!
//! Every dataset: [`STREAM_GC_GRACE_NS`] 10 min — one-shot reads of ≤ 1 s;
//! 10× the lake's 60 s floor, 20× the runner's 30 s quote freshness budget.
//! `bars` S1 and `bars_rest` held 30 min while the runner's tail pinned a
//! generation through its journal carry, which it no longer writes.
//!
//! A generation lives at most grace + one pass interval after it is
//! superseded. At the 5 s commit cadence that is ≈ 150 generations per
//! partition at any moment, against thousands per day without gc.
//!
//! # Lock budget
//!
//! The streaming writer waits [`stock_lake::layout::LOCK_WAIT`] (5 s) for a
//! partition lock and the collector ends its run on a failed commit; the
//! runner waits `stock_domain::sqlite::BUSY_TIMEOUT_MS` (5 s) for
//! `runtime.sqlite`. Selecting reads every manifest of the partition, and cold
//! that is slow: the 2026-10-07 dry run read ≈ 305,000 manifests in 33 min
//! (≈ 6 ms each, disk-bound). So the selection (`stock_lake::gc_plan`) holds
//! **no** lock, and the plan is applied in chunks of [`MAX_COLLECT_PER_LOCK`]
//! (`stock_lake::tombstone_planned`): one hold of the partition lock is at
//! most that many renames, then one more for at most that many directory
//! removals
//! (heartbeat every 64). A pass runs off the session's event loop
//! (`tokio::task::spawn_blocking`), one at a time.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use stock_data::calendar::session::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_lake::compaction::{
    DEFAULT_MIN_GRACE_NS, DeferredSweep, GcLimits, GcReport, GcRequest, gc_plan,
    plan_tombstone_purge, purge_tombstones, tombstone_planned,
};
use stock_lake::layout;

use crate::error::StreamError;

const SECOND_NS: i64 = 1_000_000_000;

/// Reader grace of every collector dataset (module doc, "Grace values").
pub const STREAM_GC_GRACE_NS: i64 = 10 * 60 * SECOND_NS;
/// How often a serving collector runs a pass over its session's partitions.
pub const GC_PASS_INTERVAL: Duration = Duration::from_secs(120);
/// After a session window closes, when the last pass of that session runs:
/// the grace plus a minute, so every generation superseded before the close is
/// past its grace by then.
pub const POST_SESSION_GC_DELAY_NS: i64 = STREAM_GC_GRACE_NS + 60 * SECOND_NS;
/// The session dates an M1 dataset of the collector keeps (module doc,
/// "Retention"): the depth of the runner's intraday seed (`stock-host`
/// `lake_intraday.rs` `MAX_SEED_SESSIONS`).
pub const M1_RETENTION_SESSIONS: usize = 5;
/// The writer id a retention removal holds the partition lock under.
const RETENTION_WRITER: &str = "stock-stream-retention";
/// Generations tombstoned, then removed, under one lock hold (module doc,
/// "Lock budget"): at a few milliseconds a rename or removal, ≈ 1 s against
/// the 5 s a waiting writer allows.
pub const MAX_COLLECT_PER_LOCK: usize = 128;
/// How old a tombstone must be before it is purged (module doc,
/// "Tombstones"): one day, by the file's modification time — the
/// generation's commit.
pub const TOMBSTONE_PURGE_AGE_NS: i64 = 24 * 3_600 * SECOND_NS;
/// `GcRequest::quarantine_grace_ns`: quarantined output is never collected
/// by this path.
const NEVER_NS: i64 = i64::MAX;

/// Which dated partitions of a dataset the collector keeps (module doc,
/// "Retention").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Retention {
    /// The pass's own session date only.
    Session,
    /// The newest this many session dates, the pass's own included.
    Sessions(usize),
    /// Every date.
    Kept,
}

/// One dataset the collector writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StreamDataset {
    /// Dataset directory below the lake root.
    pub name: &'static str,
    /// The `tf=` segment the collector writes it at.
    pub timeframe: &'static str,
    /// Which of its dated partitions are kept (module doc, "Retention").
    pub retention: Retention,
}

impl StreamDataset {
    /// The dataset's reader grace (module doc, "Grace values").
    pub const fn grace_ns(&self) -> i64 {
        STREAM_GC_GRACE_NS
    }
}

/// Every dataset and timeframe the collector writes
/// (`collector.rs` `serve`: `LakeWriter` S1, `QuoteWriter`, the tape's two
/// `LakeWriter::for_dataset` M1 writers and its `RestCoverageWriter`,
/// `ViWriter`).
pub const STREAM_DATASETS: [StreamDataset; 14] = [
    StreamDataset {
        name: crate::quotes::QUOTES_DATASET,
        timeframe: "S1",
        retention: Retention::Session,
    },
    StreamDataset {
        name: crate::flow::TRADE_FLOW_DATASET,
        timeframe: "S1",
        retention: Retention::Session,
    },
    StreamDataset {
        name: crate::large_prints::TRADE_PRINTS_LARGE_DATASET,
        timeframe: "S1",
        retention: Retention::Session,
    },
    StreamDataset {
        name: crate::pipeline::BARS_DATASET,
        timeframe: "S1",
        retention: Retention::Session,
    },
    // The opening call's expected price before 09:00 (FIX-1025 D4,
    // `stock-lake` `OPEN_AUCTION_DATASET`, `open_auction.rs`): an estimate of
    // its own morning with no later reader.
    StreamDataset {
        name: stock_lake::schema::OPEN_AUCTION_DATASET,
        timeframe: "S1",
        retention: Retention::Session,
    },
    StreamDataset {
        name: crate::tape::TAPE_DATASET,
        timeframe: "M1",
        retention: Retention::Sessions(M1_RETENTION_SESSIONS),
    },
    StreamDataset {
        name: crate::tape::TAPE_EXT_DATASET,
        timeframe: "M1",
        retention: Retention::Sessions(M1_RETENTION_SESSIONS),
    },
    StreamDataset {
        name: crate::nxt::NXT_DATASET,
        timeframe: "M1",
        retention: Retention::Sessions(M1_RETENTION_SESSIONS),
    },
    // What the REST tape received (`crate::rest_coverage`): a snapshot
    // generation per commit like every dataset here, whose superseded ones no
    // reader reads (`stock-host` `rest_coverage.rs` reads `CURRENT`). Not
    // listed before 2026-10-30, so nothing collected them: KR 10-20..10-30
    // stood at ≈ 342,000 generations, each a directory, a Parquet file and a
    // manifest.
    StreamDataset {
        name: crate::rest_coverage::BARS_REST_COVERAGE_DATASET,
        timeframe: "M1",
        retention: Retention::Sessions(M1_RETENTION_SESSIONS),
    },
    StreamDataset {
        name: crate::vi::VI_STATE_DATASET,
        timeframe: "S1",
        retention: Retention::Kept,
    },
    StreamDataset {
        name: crate::ranks::RANK_SNAP_DATASET,
        timeframe: "S1",
        retention: Retention::Kept,
    },
    StreamDataset {
        name: crate::sector_index::SECTOR_INDEX_SNAP_DATASET,
        timeframe: "S1",
        retention: Retention::Kept,
    },
    StreamDataset {
        name: crate::investor_intraday::INVESTOR_INTRADAY_DATASET,
        timeframe: "S1",
        retention: Retention::Kept,
    },
    StreamDataset {
        name: crate::coverage::STREAM_COVERAGE_DATASET,
        timeframe: "S1",
        retention: Retention::Kept,
    },
];

/// The collector dataset called `name`.
pub fn stream_dataset(name: &str) -> Option<StreamDataset> {
    STREAM_DATASETS
        .iter()
        .copied()
        .find(|dataset| dataset.name == name)
}

/// What used to be the trial-pin authority (`--runtime-db`). No pass reads it:
/// runtime generation 29 holds no trial evidence (FIX-1025 B5/B7), so the
/// collector's datasets keep by reader grace and retention windows and the
/// retired sweep by its marker and grace. The callers still hand it in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinAuthority {
    /// The runtime's `runtime.sqlite`.
    Runtime(PathBuf),
    /// None given: the retired sweep collects nothing.
    Absent,
}

/// Plan (read only) or apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GcMode {
    /// Select exactly as an apply would; touch nothing — no lock, no rename,
    /// no write to `runtime.sqlite` (it is opened read only).
    Plan,
    /// Tombstone and delete.
    Apply,
}

/// One collector partition.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StreamPartition {
    /// Its dataset.
    pub dataset: StreamDataset,
    /// Market code, e.g. `KR`.
    pub market: String,
    /// Session date, `YYYY-MM-DD`.
    pub date: String,
    /// Partition below the dataset: `market=KR/tf=S1/date=…/bucket=07`.
    pub partition: String,
}

/// What gc did, or would do, to one partition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartitionGc {
    /// Generations removed (apply) or that would be (plan).
    pub generations: u64,
    /// Bytes of those generations' data.
    pub bytes: u64,
    /// Superseded generations kept for their reader grace.
    pub retained_in_grace: u64,
    /// Superseded generations kept for a pin: none since the passes read no
    /// pin (module doc, "What is kept"); the CLI still reports the column.
    pub retained_pinned: u64,
    /// Superseded generations kept by the price-basis lineage or because
    /// their manifest could not be read.
    pub retained_other: u64,
    /// Generations the authority would let go if a partition it has no entry
    /// for were permission (plan only; module doc, "What is kept").
    pub blocked_generations: u64,
    /// Bytes of [`PartitionGc::blocked_generations`].
    pub blocked_bytes: u64,
    /// Tombstones left behind and removed by age (apply) or that would be
    /// (plan) — module doc, "Tombstones". A generation this pass collects
    /// takes its own tombstone with it and is counted in `generations` only.
    pub tombstones: u64,
    /// Bytes of those tombstone files.
    pub tombstone_bytes: u64,
    /// Why the partition was not (fully) collected, when it was not.
    pub skipped: Option<String>,
}

/// Sums of [`PartitionGc`] over partitions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GcTotals {
    /// Partitions visited.
    pub partitions: u64,
    /// Generations removed / to remove.
    pub generations: u64,
    /// Bytes removed / to remove.
    pub bytes: u64,
    /// Kept for grace.
    pub retained_in_grace: u64,
    /// Kept for a pin.
    pub retained_pinned: u64,
    /// Kept for lineage or an unreadable manifest.
    pub retained_other: u64,
    /// Plan only: held back by an absent pin entry.
    pub blocked_generations: u64,
    /// Plan only: bytes held back by an absent pin entry.
    pub blocked_bytes: u64,
    /// Tombstones removed / to remove.
    pub tombstones: u64,
    /// Bytes of those tombstones.
    pub tombstone_bytes: u64,
    /// Skip reasons and how many partitions each covers.
    pub skipped: BTreeMap<String, u64>,
    /// The first full reason seen for each class of [`GcTotals::skipped`] —
    /// the class alone said "runtime db unavailable" and not why.
    pub skip_details: BTreeMap<String, String>,
}

impl GcTotals {
    /// Adds the totals `more` into these.
    pub fn merge(&mut self, more: &GcTotals) {
        self.partitions += more.partitions;
        self.generations += more.generations;
        self.bytes += more.bytes;
        self.retained_in_grace += more.retained_in_grace;
        self.retained_pinned += more.retained_pinned;
        self.retained_other += more.retained_other;
        self.blocked_generations += more.blocked_generations;
        self.blocked_bytes += more.blocked_bytes;
        self.tombstones += more.tombstones;
        self.tombstone_bytes += more.tombstone_bytes;
        for (reason, count) in &more.skipped {
            *self.skipped.entry(reason.clone()).or_default() += count;
        }
        for (class, detail) in &more.skip_details {
            self.skip_details
                .entry(class.clone())
                .or_insert_with(|| detail.clone());
        }
    }

    /// Adds one partition's result.
    pub fn add(&mut self, one: &PartitionGc) {
        self.partitions += 1;
        self.generations += one.generations;
        self.bytes += one.bytes;
        self.retained_in_grace += one.retained_in_grace;
        self.retained_pinned += one.retained_pinned;
        self.retained_other += one.retained_other;
        self.blocked_generations += one.blocked_generations;
        self.blocked_bytes += one.blocked_bytes;
        self.tombstones += one.tombstones;
        self.tombstone_bytes += one.tombstone_bytes;
        if let Some(reason) = &one.skipped {
            *self.skipped.entry(skip_class(reason)).or_default() += 1;
            self.skip_details
                .entry(skip_class(reason))
                .or_insert_with(|| reason.clone());
        }
    }
}

/// A skip reason without its partition-specific detail, for counting.
fn skip_class(reason: &str) -> String {
    reason
        .split_once(':')
        .map_or(reason, |(class, _)| class)
        .to_string()
}

// ── enumeration ───────────────────────────────────────────────────────────────

/// Every bucket partition of `market`'s session `date_iso` the collector
/// datasets hold, in dataset then partition order.
///
/// # Errors
///
/// [`StreamError::Io`] when a directory exists and cannot be listed.
pub fn session_partitions(
    root: &Path,
    market: MarketId,
    date_iso: &str,
) -> Result<Vec<StreamPartition>, StreamError> {
    let mut found = Vec::new();
    for dataset in STREAM_DATASETS {
        let date_dir = root
            .join(dataset.name)
            .join(format!("market={}", market.code()))
            .join(format!("tf={}", dataset.timeframe))
            .join(format!("date={date_iso}"));
        for bucket in subdirs(&date_dir, "bucket=")? {
            found.push(StreamPartition {
                dataset,
                market: market.code().to_string(),
                date: date_iso.to_string(),
                partition: format!(
                    "market={}/tf={}/date={date_iso}/{bucket}",
                    market.code(),
                    dataset.timeframe
                ),
            });
        }
    }
    Ok(found)
}

/// Every collector partition of `datasets` below `root`, dated on or before
/// `today(market) - older_than_days` (market-local dates at `now_ns`).
///
/// # Errors
///
/// [`StreamError::Io`] when a directory exists and cannot be listed.
pub fn lake_partitions(
    root: &Path,
    datasets: &[StreamDataset],
    older_than_days: u32,
    now_ns: i64,
) -> Result<Vec<StreamPartition>, StreamError> {
    let mut found = Vec::new();
    for dataset in datasets {
        for market_dir in subdirs(&root.join(dataset.name), "market=")? {
            let code = &market_dir["market=".len()..];
            let Ok(market) = MarketId::from_code(code) else {
                continue;
            };
            let newest = local_datetime(now_ns, market_tz(market))
                .date_naive()
                .checked_sub_days(chrono::Days::new(u64::from(older_than_days)))
                .map(|date| date.format("%Y-%m-%d").to_string());
            let Some(newest) = newest else {
                continue;
            };
            let tf_dir = root
                .join(dataset.name)
                .join(&market_dir)
                .join(format!("tf={}", dataset.timeframe));
            for date_dir in subdirs(&tf_dir, "date=")? {
                let date = &date_dir["date=".len()..];
                if chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err()
                    || date > newest.as_str()
                {
                    continue;
                }
                for bucket in subdirs(&tf_dir.join(&date_dir), "bucket=")? {
                    found.push(StreamPartition {
                        dataset: *dataset,
                        market: code.to_string(),
                        date: date.to_string(),
                        partition: format!(
                            "{market_dir}/tf={}/{date_dir}/{bucket}",
                            dataset.timeframe
                        ),
                    });
                }
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Every collector partition of `market` dated before `date_iso`.
///
/// # Errors
///
/// [`StreamError::Io`] when a directory exists and cannot be listed.
pub fn partitions_before(
    root: &Path,
    market: MarketId,
    date_iso: &str,
) -> Result<Vec<StreamPartition>, StreamError> {
    let mut found = Vec::new();
    for dataset in STREAM_DATASETS {
        let tf_dir = root
            .join(dataset.name)
            .join(format!("market={}", market.code()))
            .join(format!("tf={}", dataset.timeframe));
        for date_dir in subdirs(&tf_dir, "date=")? {
            let date = &date_dir["date=".len()..];
            if chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err() || date >= date_iso {
                continue;
            }
            for bucket in subdirs(&tf_dir.join(&date_dir), "bucket=")? {
                found.push(StreamPartition {
                    dataset,
                    market: market.code().to_string(),
                    date: date.to_string(),
                    partition: format!(
                        "market={}/tf={}/{date_dir}/{bucket}",
                        market.code(),
                        dataset.timeframe
                    ),
                });
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Purges the tombstones of `partitions` that are [`TOMBSTONE_PURGE_AGE_NS`]
/// old (module doc, "Tombstones") and collects nothing.
pub fn purge_pass(
    root: &Path,
    partitions: &[StreamPartition],
    now_ns: i64,
    cancel: &AtomicBool,
) -> Vec<PartitionResult> {
    tombstone_pass(
        root,
        partitions,
        now_ns,
        TOMBSTONE_PURGE_AGE_NS,
        GcMode::Apply,
        cancel,
    )
}

/// The tombstones of `partitions` whose data is gone and that are at least
/// `min_age_ns` old: counted ([`GcMode::Plan`]: two directory listings per
/// partition, no lock, no file opened) or removed ([`GcMode::Apply`], in
/// chunks of [`MAX_COLLECT_PER_LOCK`] under the partition lock). Collects no
/// generation. A partition the lake refuses is its skip reason.
pub fn tombstone_pass(
    root: &Path,
    partitions: &[StreamPartition],
    now_ns: i64,
    min_age_ns: i64,
    mode: GcMode,
    cancel: &AtomicBool,
) -> Vec<PartitionResult> {
    let mut results = Vec::with_capacity(partitions.len());
    for part in partitions {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut out = PartitionGc::default();
        let outcome = match mode {
            GcMode::Plan => plan_tombstone_purge(
                root,
                part.dataset.name,
                &part.partition,
                min_age_ns,
                now_ns,
            )
            .map(|plan| (plan.purgeable.len() as u64, plan.bytes))
            .map_err(|error| format!("lake refused: {error}")),
            GcMode::Apply => purge_partition_tombstones(root, part, now_ns, min_age_ns, cancel),
        };
        note_purge(&mut out, outcome);
        results.push((part.clone(), out));
    }
    results
}

/// Names of the subdirectories of `dir` starting with `prefix`, sorted; empty
/// when `dir` does not exist.
fn subdirs(dir: &Path, prefix: &str) -> Result<Vec<String>, StreamError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(dir, &error)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error(dir, &error))?;
        let is_dir = entry
            .file_type()
            .map_err(|error| io_error(&entry.path(), &error))?
            .is_dir();
        if let Some(name) = entry.file_name().to_str()
            && is_dir
            && name.starts_with(prefix)
            && name.len() > prefix.len()
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}

fn io_error(path: &Path, error: &std::io::Error) -> StreamError {
    StreamError::Io {
        path: path.display().to_string(),
        kind: format!("{:?}", error.kind()),
    }
}

/// Bytes of every file below `dir` (0 when it is gone).
fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_bytes(&entry.path()),
            Ok(_) => entry.metadata().map_or(0, |meta| meta.len()),
            Err(_) => 0,
        })
        .sum()
}

// ── one partition ─────────────────────────────────────────────────────────────

fn request<'a>(root: &'a Path, part: &'a StreamPartition, now_ns: i64) -> GcRequest<'a> {
    GcRequest {
        root,
        dataset: part.dataset.name,
        partition: &part.partition,
        grace_ns: part.dataset.grace_ns(),
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: NEVER_NS,
        now_ns,
        pinned: &[],
    }
}

fn limits(part: &StreamPartition) -> GcLimits {
    GcLimits {
        superseded_grace_ns: part.dataset.grace_ns(),
    }
}

fn note_retention(out: &mut PartitionGc, report: &GcReport) {
    out.retained_in_grace = report.retained_in_grace.len() as u64;
    out.retained_pinned = report.retained_pinned.len() as u64;
    out.retained_other = (report.retained_lineage.len() + report.skipped_corrupt.len()) as u64;
}

fn generation_bytes(root: &Path, part: &StreamPartition, generations: &[u64]) -> u64 {
    let Ok(dir) = layout::partition_dir(root, part.dataset.name, &part.partition) else {
        return 0;
    };
    generations
        .iter()
        .map(|generation| dir_bytes(&layout::generation_dir(&dir, *generation)))
        .sum()
}

/// Plans one partition: the result so far and the generations to collect, or
/// the result that says why nothing will be.
fn plan_one(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
) -> Result<(PartitionGc, Vec<u64>), PartitionGc> {
    let mut out = PartitionGc::default();
    match gc_plan(&request(root, part, now_ns), limits(part)) {
        Ok(report) => {
            note_retention(&mut out, &report);
            Ok((out, report.collected))
        }
        Err(error) => {
            out.skipped = Some(format!("lake refused: {error}"));
            Err(out)
        }
    }
}

/// Plans one partition: what an apply would remove now — tombstones first,
/// as the apply does.
fn plan_partition(root: &Path, part: &StreamPartition, now_ns: i64) -> PartitionGc {
    let mut out = match plan_one(root, part, now_ns) {
        Ok((mut out, collect)) => {
            out.generations = collect.len() as u64;
            out.bytes = generation_bytes(root, part, &collect);
            out
        }
        Err(out) => out,
    };
    if let Ok(plan) = plan_tombstone_purge(
        root,
        part.dataset.name,
        &part.partition,
        TOMBSTONE_PURGE_AGE_NS,
        now_ns,
    ) {
        out.tombstones = plan.purgeable.len() as u64;
        out.tombstone_bytes = plan.bytes;
    }
    out
}

/// Purges a partition's tombstones that are at least `min_age_ns` old and
/// whose data is gone, in chunks of [`MAX_COLLECT_PER_LOCK`] under the
/// partition lock. Returns `(purged, bytes)`, or why it stopped.
fn purge_partition_tombstones(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
    min_age_ns: i64,
    cancel: &AtomicBool,
) -> Result<(u64, u64), String> {
    let plan = plan_tombstone_purge(root, part.dataset.name, &part.partition, min_age_ns, now_ns)
        .map_err(|error| format!("lake refused: {error}"))?;
    let average = plan
        .bytes
        .checked_div(plan.purgeable.len() as u64)
        .unwrap_or(0);
    let mut purged = 0_u64;
    for chunk in plan.purgeable.chunks(MAX_COLLECT_PER_LOCK) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        purged += purge_tombstones(root, part.dataset.name, &part.partition, chunk)
            .map_err(|error| format!("tombstone purge failed: {error}"))?
            .len() as u64;
    }
    let bytes = if purged == plan.purgeable.len() as u64 {
        plan.bytes
    } else {
        purged * average
    };
    Ok((purged, bytes))
}

/// Tombstones one chunk of a plan under the partition lock; the deletion runs
/// after it is released.
fn tombstone_chunk(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
    chunk: &[u64],
) -> Result<DeferredSweep, String> {
    tombstone_planned(&request(root, part, now_ns), chunk)
        .map_err(|error| format!("lake refused: {error}"))
}

/// Collects one partition: one plan without any lock, then its generations in
/// chunks of [`MAX_COLLECT_PER_LOCK`] (module doc, "Lock budget"). Stops at a
/// chunk boundary when `cancel` is set; nothing is left half done.
fn collect_partition(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
    cancel: &AtomicBool,
) -> PartitionGc {
    // Tombstones left behind (a crash between a data deletion and its
    // tombstone's removal, a lake written before) first: this pass's own
    // collection leaves none, so a dry run reports exactly what an apply
    // purges.
    let purged = purge_partition_tombstones(root, part, now_ns, TOMBSTONE_PURGE_AGE_NS, cancel);
    let (mut out, planned) = match plan_one(root, part, now_ns) {
        Ok(planned) => planned,
        Err(mut skipped) => {
            note_purge(&mut skipped, purged);
            return skipped;
        }
    };
    note_purge(&mut out, purged);
    for chunk in planned.chunks(MAX_COLLECT_PER_LOCK) {
        if cancel.load(Ordering::Relaxed) {
            out.skipped = Some("cancelled".to_string());
            break;
        }
        let sweep = match tombstone_chunk(root, part, now_ns, chunk) {
            Ok(sweep) => sweep,
            Err(reason) => {
                out.skipped = Some(reason);
                break;
            }
        };
        let sizes: BTreeMap<u64, u64> = sweep
            .tombstoned()
            .iter()
            .map(|generation| {
                (
                    *generation,
                    dir_bytes(&layout::generation_dir(sweep.partition_dir(), *generation)),
                )
            })
            .collect();
        // Each tombstone goes with its data (module doc, "Tombstones").
        match sweep.finish_removing_tombstones() {
            Ok(report) => {
                out.generations += report.collected.len() as u64;
                out.bytes += report
                    .collected
                    .iter()
                    .map(|generation| sizes.get(generation).copied().unwrap_or(0))
                    .sum::<u64>();
            }
            Err(error) => {
                // The manifests are tombstoned and unreachable already; their
                // data is `stock_lake::recover`'s to remove, and a tombstone
                // whose data went the age purge's.
                out.skipped = Some(format!("deletion failed: {error}"));
                break;
            }
        }
    }
    out
}

fn note_purge(out: &mut PartitionGc, purged: Result<(u64, u64), String>) {
    match purged {
        Ok((count, bytes)) => {
            out.tombstones = count;
            out.tombstone_bytes = bytes;
        }
        Err(reason) => {
            out.skipped.get_or_insert(reason);
        }
    }
}

// ── passes ────────────────────────────────────────────────────────────────────

/// One partition's result, with its address.
pub type PartitionResult = (StreamPartition, PartitionGc);

/// Runs `mode` over `partitions` in order. One partition's failure is its
/// skip reason, never the end of the pass. `_authority` is not read (module
/// doc, "What is kept"): the parameter is the callers' until their
/// `--runtime-db` goes with the retired sweep's pins.
pub fn run_pass(
    root: &Path,
    partitions: &[StreamPartition],
    now_ns: i64,
    _authority: &PinAuthority,
    mode: GcMode,
    cancel: &AtomicBool,
) -> Vec<PartitionResult> {
    let mut results = Vec::with_capacity(partitions.len());
    for part in partitions {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let outcome = match mode {
            GcMode::Plan => plan_partition(root, part, now_ns),
            GcMode::Apply => collect_partition(root, part, now_ns, cancel),
        };
        results.push((part.clone(), outcome));
    }
    results
}

/// Totals per `(dataset, market)`.
pub fn totals_by_dataset_market(
    results: &[PartitionResult],
) -> BTreeMap<(&'static str, String), GcTotals> {
    let mut totals: BTreeMap<(&'static str, String), GcTotals> = BTreeMap::new();
    for (part, outcome) in results {
        totals
            .entry((part.dataset.name, part.market.clone()))
            .or_default()
            .add(outcome);
    }
    totals
}

/// Logs a pass's totals, one line per dataset and market that had anything
/// to report.
pub fn log_pass(stage: &str, results: &[PartitionResult]) {
    for ((dataset, market), total) in totals_by_dataset_market(results) {
        if total.generations == 0 && total.tombstones == 0 && total.skipped.is_empty() {
            continue;
        }
        tracing::info!(
            stage,
            dataset,
            market = %market,
            partitions = total.partitions,
            reclaimed_generations = total.generations,
            reclaimed_bytes = total.bytes,
            retained_in_grace = total.retained_in_grace,
            retained_pinned = total.retained_pinned,
            purged_tombstones = total.tombstones,
            purged_tombstone_bytes = total.tombstone_bytes,
            skipped = ?total.skipped,
            skip_details = ?total.skip_details,
            "lake gc"
        );
    }
}

// ── retention ─────────────────────────────────────────────────────────────────

/// What the retention sweep did, or would do, to one dated directory of one
/// dataset (module doc, "Retention").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetentionDrop {
    /// The dataset.
    pub dataset: StreamDataset,
    /// Market code, e.g. `KR`.
    pub market: String,
    /// The session date removed, `YYYY-MM-DD`.
    pub date: String,
    /// Bucket partitions removed (apply) or that would be (plan).
    pub partitions: u64,
    /// Bytes of those partitions.
    pub bytes: u64,
    /// Why a partition of the date was not removed, when one was not.
    pub skipped: Option<String>,
}

/// The dated directories of `dataset` for `market` its [`Retention`] no longer
/// keeps at the session `date_iso`, oldest first: before `date_iso` for
/// [`Retention::Session`], past the newest `n` dates up to `date_iso` for
/// [`Retention::Sessions`], none for [`Retention::Kept`]. A date after
/// `date_iso`, or a directory whose name is no date, is never listed.
///
/// # Errors
///
/// [`StreamError::Io`] when a directory exists and cannot be listed.
pub fn retention_dates(
    root: &Path,
    dataset: StreamDataset,
    market: MarketId,
    date_iso: &str,
) -> Result<Vec<String>, StreamError> {
    let tf_dir = root
        .join(dataset.name)
        .join(format!("market={}", market.code()))
        .join(format!("tf={}", dataset.timeframe));
    let mut dates: Vec<String> = subdirs(&tf_dir, "date=")?
        .into_iter()
        .map(|dir| dir["date=".len()..].to_string())
        .filter(|date| {
            chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok() && date.as_str() <= date_iso
        })
        .collect();
    dates.sort();
    Ok(match dataset.retention {
        Retention::Kept => Vec::new(),
        Retention::Session => dates
            .into_iter()
            .filter(|date| date.as_str() < date_iso)
            .collect(),
        Retention::Sessions(kept) => {
            let drop = dates.len().saturating_sub(kept);
            dates.truncate(drop);
            dates
        }
    })
}

/// Removes one bucket partition whole: under its lock, `CURRENT` first — a
/// reader resolving it from then on finds no partition — then every other
/// entry but the lock, then the lock and the empty directory. Returns the
/// bytes removed.
fn drop_partition(root: &Path, dataset: &str, partition: &str) -> Result<u64, String> {
    let dir = layout::partition_dir(root, dataset, partition)
        .map_err(|error| format!("lake refused: {error}"))?;
    let bytes = dir_bytes(&dir);
    let lock = stock_lake::PartitionLock::acquire(&dir, RETENTION_WRITER, layout::LOCK_WAIT)
        .map_err(|error| format!("partition locked: {error}"))?;
    layout::remove_file(&layout::current_path(&dir))
        .map_err(|error| format!("removal failed: {error}"))?;
    for (name, is_dir) in
        layout::list_dir(&dir).map_err(|error| format!("listing failed: {error}"))?
    {
        if name == layout::LOCK_FILE {
            continue;
        }
        let path = dir.join(&name);
        let removed = if is_dir {
            layout::remove_dir_all(&path)
        } else {
            layout::remove_file(&path)
        };
        removed.map_err(|error| format!("removal failed: {error}"))?;
    }
    lock.release()
        .map_err(|error| format!("lock release failed: {error}"))?;
    std::fs::remove_dir(&dir).map_err(|error| format!("removal failed: {error:?}"))?;
    Ok(bytes)
}

/// The retention sweep of `market` at its session `date_iso` (module doc,
/// "Retention"): every dated directory of every collector dataset its
/// [`Retention`] no longer keeps, each bucket partition removed whole
/// ([`GcMode::Apply`]) or counted ([`GcMode::Plan`], which touches nothing).
/// A partition that cannot be removed now (locked, a removal refused) is its
/// date's skip reason and is tried again at the next pass; the date's
/// directory goes when its last partition has. Stops between partitions when
/// `cancel` is set.
pub fn retention_pass(
    root: &Path,
    market: MarketId,
    date_iso: &str,
    mode: GcMode,
    cancel: &AtomicBool,
) -> Vec<RetentionDrop> {
    let mut results = Vec::new();
    for dataset in STREAM_DATASETS {
        let dates = match retention_dates(root, dataset, market, date_iso) {
            Ok(dates) => dates,
            Err(error) => {
                results.push(RetentionDrop {
                    dataset,
                    market: market.code().to_string(),
                    date: String::new(),
                    partitions: 0,
                    bytes: 0,
                    skipped: Some(format!("listing failed: {error}")),
                });
                continue;
            }
        };
        for date in dates {
            if cancel.load(Ordering::Relaxed) {
                return results;
            }
            let date_dir = root
                .join(dataset.name)
                .join(format!("market={}", market.code()))
                .join(format!("tf={}", dataset.timeframe))
                .join(format!("date={date}"));
            let mut out = RetentionDrop {
                dataset,
                market: market.code().to_string(),
                date: date.clone(),
                partitions: 0,
                bytes: 0,
                skipped: None,
            };
            let buckets = match subdirs(&date_dir, "bucket=") {
                Ok(buckets) => buckets,
                Err(error) => {
                    out.skipped = Some(format!("listing failed: {error}"));
                    results.push(out);
                    continue;
                }
            };
            for bucket in buckets {
                let partition = format!(
                    "market={}/tf={}/date={date}/{bucket}",
                    market.code(),
                    dataset.timeframe
                );
                match mode {
                    GcMode::Plan => {
                        out.partitions += 1;
                        out.bytes += layout::partition_dir(root, dataset.name, &partition)
                            .map_or(0, |dir| dir_bytes(&dir));
                    }
                    GcMode::Apply => match drop_partition(root, dataset.name, &partition) {
                        Ok(bytes) => {
                            out.partitions += 1;
                            out.bytes += bytes;
                        }
                        Err(reason) => {
                            out.skipped.get_or_insert(format!("{partition}: {reason}"));
                        }
                    },
                }
            }
            if mode == GcMode::Apply && out.skipped.is_none() {
                // Empty now; anything else in it (a stray file) keeps it.
                let _kept_when_not_empty = std::fs::remove_dir(&date_dir);
            }
            results.push(out);
        }
    }
    results
}

/// Logs a retention sweep, one line per dataset and date it removed or could
/// not.
pub fn log_retention(stage: &str, results: &[RetentionDrop]) {
    for drop in results {
        tracing::info!(
            stage,
            dataset = drop.dataset.name,
            market = %drop.market,
            date = %drop.date,
            removed_partitions = drop.partitions,
            removed_bytes = drop.bytes,
            skipped = ?drop.skipped,
            "lake retention"
        );
    }
}

/// A collector session's pass, off the event loop: lists the session's
/// partitions, collects them and logs what it reclaimed, then removes the
/// dated partitions the datasets' retention no longer keeps (module doc,
/// "Retention"). With `purge_earlier_dates` it then purges the tombstones of
/// `market`'s earlier dates (module doc, "Tombstones").
#[allow(clippy::too_many_arguments)]
pub fn spawn_session_pass(
    root: PathBuf,
    market: MarketId,
    date_iso: String,
    authority: PinAuthority,
    stage: &'static str,
    purge_earlier_dates: bool,
    cancel: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    tokio::task::spawn_blocking(move || {
        let now_ns = match crate::wall_clock_ns() {
            Ok(now) => now,
            Err(error) => {
                tracing::error!(stage, "lake gc: {error}");
                return;
            }
        };
        let partitions = match session_partitions(&root, market, &date_iso) {
            Ok(partitions) => partitions,
            Err(error) => {
                tracing::error!(stage, market = market.code(), date = %date_iso, "lake gc: {error}");
                return;
            }
        };
        let results = run_pass(
            &root,
            &partitions,
            now_ns,
            &authority,
            GcMode::Apply,
            &cancel,
        );
        log_pass(stage, &results);
        log_retention(
            stage,
            &retention_pass(&root, market, &date_iso, GcMode::Apply, &cancel),
        );
        if purge_earlier_dates {
            match partitions_before(&root, market, &date_iso) {
                Ok(earlier) => {
                    log_pass("tombstones", &purge_pass(&root, &earlier, now_ns, &cancel))
                }
                Err(error) => {
                    tracing::error!(market = market.code(), "lake gc tombstones: {error}");
                }
            }
        }
    })
}
