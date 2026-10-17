//! Garbage collection of the collector's own streaming partitions.
//!
//! The collector commits every intraday partition it writes as a **snapshot
//! generation** — the whole day of that bucket so far — every
//! [`crate::pipeline::DEFAULT_BATCH_INTERVAL_NS`] (5 s) or 512 rows. That is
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
//! * **trial pins** — `bars` (`tf=S1`) and `bars_rest` generations are named by
//!   the runner's tails (`stock-host` `lake_tail.rs`, `runner.rs`
//!   `generation_address`) in its journal carry and in registered trials
//!   (`trial_lake_pin`). Those are kept by the pin authority
//!   (`stock_runtime::lake_pins`): the decision and the manifest renames run
//!   under `runtime.sqlite`'s retention lock
//!   (`stock_domain::sqlite::research::with_retention_lock_compatible`), the
//!   data deletion after it — the contract `stock-py` `lake_gc_from_authority`
//!   already follows. The lock accepts a file the runtime has not yet
//!   migrated to this build's generation when its evidence tables are laid
//!   out as this build's (2026-10-07: the file was at generation 10, the
//!   release at 17, and the exact-generation lock refused every partition);
//!   the dry run applies the same rule. A partition the authority has **no entry** for is
//!   *unknown*, never permission (`LakePins::pinned`): it is skipped and
//!   reported. Without a runtime database (`--runtime-db`) these two datasets
//!   are not collected at all.
//!
//! Quarantined output is evidence and is never collected here.
//!
//! # Tombstones
//!
//! gc renames a collected generation's manifest to
//! `_manifests/gen-<n>.json.tombstone` before deleting `gen-<n>/`, and nothing
//! in the lake ever removed the tombstone: one file per commit per day, ≈
//! 280,000 of them once the history is swept. The only reader is
//! `stock_lake::recover`, which deletes `gen-<n>/` when gc died between the
//! rename and the deletion; readers follow `CURRENT`, commit never reuses a
//! number behind `CURRENT`, and the price-basis lineage reads live manifests
//! only (`stock_lake::compaction::plan_tombstone_purge`). So a tombstone is
//! purged when its generation is behind `CURRENT`, its `gen-<n>/` is gone
//! (the recover case is never touched) and its file is at least
//! [`TOMBSTONE_PURGE_AGE_NS`] (one day) old by its modification time, which a
//! rename keeps: the manifest's write, i.e. the generation's commit. The day
//! keeps a session's record of what was collected through the session and the
//! next one; a pass purges before it collects, so the tombstones a pass
//! writes stay until the next pass and a dry run reports exactly what an
//! apply purges. A collector's passes cover its own session's date, whose
//! tombstones are never a day old, so its post-session pass also purges the
//! tombstones (only — no generation is collected there) of the market's
//! earlier dates.
//!
//! # Grace values
//!
//! | datasets | grace | binding constraint |
//! |---|---|---|
//! | `quotes`, `bars_rest_ext`, `vi_state` | [`STREAM_GC_GRACE_NS`] 10 min | one-shot reads of ≤ 1 s; 10× the lake's 60 s floor, 20× the runner's 30 s quote freshness budget |
//! | `bars` S1, `bars_rest` | [`PINNED_GC_GRACE_NS`] 30 min | a tail reads a generation **before** its pin reaches `runtime.sqlite`: the in-flight pin appears with the runner's next journal commit. Measured 2026-10-07 over 30,574 consecutive carry commits less than an hour apart: median 2.3 s, p99 14 s, p99.9 180 s |
//!
//! A generation lives at most grace + one pass interval after it is
//! superseded. At the 5 s commit cadence that is ≈ 150 (10 min) or ≈ 390
//! (30 min) generations per partition at any moment, against thousands per
//! day without gc.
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
//! (`stock_lake::tombstone_planned`): one hold of the partition lock (and,
//! for a trial-pinned dataset, of the retention lock) is at most that many
//! renames, then one more for at most that many directory removals
//! (heartbeat every 64). A pass runs off the session's event loop
//! (`tokio::task::spawn_blocking`), one at a time.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use stock_data::calendar::session::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::sqlite::research::{
    EvidenceRows, check_lake_pin_evidence_schema, export_lake_pin_evidence,
    with_retention_lock_compatible,
};
use stock_lake::compaction::{
    DEFAULT_MIN_GRACE_NS, DeferredSweep, GcLimits, GcReport, GcRequest, gc_plan,
    plan_tombstone_purge, purge_tombstones, tombstone_planned,
};
use stock_lake::layout;
use stock_runtime::lake_pins::{LakePinEvidence, LakePins};

use crate::error::StreamError;

const SECOND_NS: i64 = 1_000_000_000;

/// Reader grace of the datasets no trial pins (module doc, "Grace values").
pub const STREAM_GC_GRACE_NS: i64 = 10 * 60 * SECOND_NS;
/// Reader grace of the datasets the runner's tails pin (module doc, "Grace
/// values").
pub const PINNED_GC_GRACE_NS: i64 = 30 * 60 * SECOND_NS;
/// How often a serving collector runs a pass over its session's partitions.
pub const GC_PASS_INTERVAL: Duration = Duration::from_secs(120);
/// After a session window closes, when the last pass of that session runs:
/// the longest grace plus a minute, so every generation superseded before the
/// close is past its grace by then.
pub const POST_SESSION_GC_DELAY_NS: i64 = PINNED_GC_GRACE_NS + 60 * SECOND_NS;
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

/// One dataset the collector writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StreamDataset {
    /// Dataset directory below the lake root.
    pub name: &'static str,
    /// The `tf=` segment the collector writes it at.
    pub timeframe: &'static str,
    /// Whether the runner pins its generations (module doc, "What is kept").
    pub trial_pinned: bool,
}

impl StreamDataset {
    /// The dataset's reader grace (module doc, "Grace values").
    pub const fn grace_ns(&self) -> i64 {
        if self.trial_pinned {
            PINNED_GC_GRACE_NS
        } else {
            STREAM_GC_GRACE_NS
        }
    }
}

/// Every dataset and timeframe the collector writes
/// (`collector.rs` `serve`: `LakeWriter` S1, `QuoteWriter`, the tape's two
/// `LakeWriter::for_dataset` M1 writers, `ViWriter`).
pub const STREAM_DATASETS: [StreamDataset; 12] = [
    StreamDataset {
        name: crate::quotes::QUOTES_DATASET,
        timeframe: "S1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::flow::TRADE_FLOW_DATASET,
        timeframe: "S1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::large_prints::TRADE_PRINTS_LARGE_DATASET,
        timeframe: "S1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::pipeline::BARS_DATASET,
        timeframe: "S1",
        trial_pinned: true,
    },
    StreamDataset {
        name: crate::tape::TAPE_DATASET,
        timeframe: "M1",
        trial_pinned: true,
    },
    StreamDataset {
        name: crate::tape::TAPE_EXT_DATASET,
        timeframe: "M1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::nxt::NXT_DATASET,
        timeframe: "M1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::vi::VI_STATE_DATASET,
        timeframe: "S1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::ranks::RANK_SNAP_DATASET,
        timeframe: "S1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::sector_index::SECTOR_INDEX_SNAP_DATASET,
        timeframe: "S1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::investor_intraday::INVESTOR_INTRADAY_DATASET,
        timeframe: "S1",
        trial_pinned: false,
    },
    StreamDataset {
        name: crate::coverage::STREAM_COVERAGE_DATASET,
        timeframe: "S1",
        trial_pinned: false,
    },
];

/// The collector dataset called `name`.
pub fn stream_dataset(name: &str) -> Option<StreamDataset> {
    STREAM_DATASETS
        .iter()
        .copied()
        .find(|dataset| dataset.name == name)
}

/// Where trial pins come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinAuthority {
    /// The runtime's `runtime.sqlite`.
    Runtime(PathBuf),
    /// None given: the trial-pinned datasets are left alone.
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
    /// Superseded generations kept because a trial or an open run read them.
    pub retained_pinned: u64,
    /// Superseded generations kept by the price-basis lineage or because
    /// their manifest could not be read.
    pub retained_other: u64,
    /// Generations the authority would let go if a partition it has no entry
    /// for were permission (plan only; module doc, "What is kept").
    pub blocked_generations: u64,
    /// Bytes of [`PartitionGc::blocked_generations`].
    pub blocked_bytes: u64,
    /// Tombstones removed (apply) or that would be (plan) — module doc,
    /// "Tombstones".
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

/// Purges the tombstones of `partitions` (module doc, "Tombstones") and
/// collects nothing.
pub fn purge_pass(
    root: &Path,
    partitions: &[StreamPartition],
    now_ns: i64,
    cancel: &AtomicBool,
) -> Vec<PartitionResult> {
    let mut results = Vec::with_capacity(partitions.len());
    for part in partitions {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut out = PartitionGc::default();
        note_purge(
            &mut out,
            purge_partition_tombstones(root, part, now_ns, cancel),
        );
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

// ── pins ──────────────────────────────────────────────────────────────────────

/// Pins read once for a whole plan (read-only connection).
pub(crate) enum PlanPins {
    /// No dataset of the plan needs them.
    NotNeeded,
    /// Produced from the authority.
    Pins(LakePins),
    /// The authority is absent or refused; the reason is the skip.
    Refused(String),
}

pub(crate) fn plan_pins(authority: &PinAuthority) -> PlanPins {
    let PinAuthority::Runtime(db) = authority else {
        return PlanPins::Refused(NO_AUTHORITY.to_string());
    };
    let rows = (|| -> Result<EvidenceRows, String> {
        let conn = rusqlite::Connection::open_with_flags(
            db,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|error| error.to_string())?;
        conn.busy_timeout(Duration::from_millis(stock_domain::sqlite::BUSY_TIMEOUT_MS))
            .map_err(|error| error.to_string())?;
        // One read transaction: trials, capsules and the carry of one instant.
        conn.execute_batch("BEGIN")
            .map_err(|error| error.to_string())?;
        // The same generation rule as the apply's retention lock, so a dry run
        // cannot read evidence an apply would refuse.
        let rows = check_lake_pin_evidence_schema(&conn)
            .and_then(|()| export_lake_pin_evidence(&conn))
            .map_err(|error| error.to_string());
        let _ = conn.execute_batch("COMMIT");
        rows
    })();
    match rows {
        Ok(rows) => match LakePinEvidence::from_rows(&rows).and_then(|evidence| evidence.produce())
        {
            Ok(pins) => PlanPins::Pins(pins),
            Err(error) => PlanPins::Refused(format!("pin authority refused: {error}")),
        },
        Err(error) => PlanPins::Refused(format!("runtime db unreadable: {error}")),
    }
}

const NO_AUTHORITY: &str = "no pin authority (--runtime-db not given)";
const NO_PIN_ENTRY: &str = "no pin entry (the authority does not know this partition)";

// ── one partition ─────────────────────────────────────────────────────────────

fn request<'a>(
    root: &'a Path,
    part: &'a StreamPartition,
    now_ns: i64,
    pinned: &'a [u64],
) -> GcRequest<'a> {
    GcRequest {
        root,
        dataset: part.dataset.name,
        partition: &part.partition,
        grace_ns: part.dataset.grace_ns(),
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: NEVER_NS,
        now_ns,
        pinned,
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

/// Plans one partition against pins already read: the result so far and the
/// generations to collect, or the result that says why nothing will be.
///
/// `report_blocked` (the dry run only) also plans a partition the authority
/// has no entry for, to say what that holds back. An apply skips it without
/// reading its manifests: such a partition is never collected, and reading
/// its growing backlog every pass would only slow the pass.
fn plan_one(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
    pins: &PlanPins,
    report_blocked: bool,
) -> Result<(PartitionGc, Vec<u64>), PartitionGc> {
    let mut out = PartitionGc::default();
    let pinned: &[u64] = if part.dataset.trial_pinned {
        match pins {
            PlanPins::Pins(pins) => match pins.pinned(part.dataset.name, &part.partition) {
                Some(pinned) => pinned,
                None => {
                    // What an absent entry holds back, for the decision on it.
                    if report_blocked
                        && let Ok(report) = gc_plan(&request(root, part, now_ns, &[]), limits(part))
                    {
                        out.blocked_generations = report.collected.len() as u64;
                        out.blocked_bytes = generation_bytes(root, part, &report.collected);
                    }
                    out.skipped = Some(NO_PIN_ENTRY.to_string());
                    return Err(out);
                }
            },
            PlanPins::Refused(reason) => {
                out.skipped = Some(reason.clone());
                return Err(out);
            }
            PlanPins::NotNeeded => {
                out.skipped = Some(NO_AUTHORITY.to_string());
                return Err(out);
            }
        }
    } else {
        &[]
    };
    match gc_plan(&request(root, part, now_ns, pinned), limits(part)) {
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
fn plan_partition(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
    pins: &PlanPins,
) -> PartitionGc {
    let mut out = match plan_one(root, part, now_ns, pins, true) {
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

/// Purges a partition's tombstones that are past [`TOMBSTONE_PURGE_AGE_NS`]
/// and whose data is gone, in chunks of [`MAX_COLLECT_PER_LOCK`] under the
/// partition lock. Pins do not matter here: a tombstone's data is already
/// deleted. Returns `(purged, bytes)`, or why it stopped.
fn purge_partition_tombstones(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
    cancel: &AtomicBool,
) -> Result<(u64, u64), String> {
    let plan = plan_tombstone_purge(
        root,
        part.dataset.name,
        &part.partition,
        TOMBSTONE_PURGE_AGE_NS,
        now_ns,
    )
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

/// Tombstones one chunk of a plan under the partition lock — and, for a
/// trial-pinned dataset, under `runtime.sqlite`'s retention lock with the pins
/// read inside it, so a trial registered since the plan is either in this
/// snapshot or waits for it (`stock-py` `lake_gc_from_authority`). The
/// deletion runs after both locks are released. `Ok(None)` = the authority
/// no longer has an entry for the partition.
fn tombstone_chunk(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
    authority: &PinAuthority,
    chunk: &[u64],
) -> Result<Option<DeferredSweep>, String> {
    if !part.dataset.trial_pinned {
        return tombstone_planned(&request(root, part, now_ns, &[]), chunk)
            .map(Some)
            .map_err(|error| format!("lake refused: {error}"));
    }
    let PinAuthority::Runtime(db) = authority else {
        return Err(NO_AUTHORITY.to_string());
    };
    with_retention_lock_compatible(
        db,
        Duration::from_millis(stock_domain::sqlite::BUSY_TIMEOUT_MS),
        |rows| -> Result<Option<DeferredSweep>, String> {
            let pins = LakePinEvidence::from_rows(rows)
                .and_then(|evidence| evidence.produce())
                .map_err(|error| format!("pin authority refused: {error}"))?;
            let Some(pinned) = pins.pinned(part.dataset.name, &part.partition) else {
                return Ok(None);
            };
            tombstone_planned(&request(root, part, now_ns, pinned), chunk)
                .map(Some)
                .map_err(|error| format!("lake refused: {error}"))
        },
    )
    .map_err(|error| format!("runtime db unavailable: {error}"))?
}

/// Collects one partition: one plan without any lock, then its generations in
/// chunks of [`MAX_COLLECT_PER_LOCK`] (module doc, "Lock budget"). Stops at a
/// chunk boundary when `cancel` is set; nothing is left half done.
fn collect_partition(
    root: &Path,
    part: &StreamPartition,
    now_ns: i64,
    authority: &PinAuthority,
    pins: &PlanPins,
    cancel: &AtomicBool,
) -> PartitionGc {
    // Tombstones first: those of this pass's own collection stay until the
    // next one, so a dry run reports exactly what an apply purges.
    let purged = purge_partition_tombstones(root, part, now_ns, cancel);
    let (mut out, planned) = match plan_one(root, part, now_ns, pins, false) {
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
        let sweep = match tombstone_chunk(root, part, now_ns, authority, chunk) {
            Ok(Some(sweep)) => sweep,
            Ok(None) => {
                out.skipped = Some(NO_PIN_ENTRY.to_string());
                break;
            }
            Err(reason) => {
                out.skipped = Some(reason);
                break;
            }
        };
        out.retained_pinned += sweep.report().retained_pinned.len() as u64;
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
        match sweep.finish() {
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
                // data is `stock_lake::recover`'s to remove.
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
/// skip reason, never the end of the pass.
///
/// The pins are read once, read only, to choose the partitions and plan them;
/// an apply reads them again under the retention lock at each rename.
pub fn run_pass(
    root: &Path,
    partitions: &[StreamPartition],
    now_ns: i64,
    authority: &PinAuthority,
    mode: GcMode,
    cancel: &AtomicBool,
) -> Vec<PartitionResult> {
    let pins = if partitions.iter().any(|part| part.dataset.trial_pinned) {
        plan_pins(authority)
    } else {
        PlanPins::NotNeeded
    };
    let mut results = Vec::with_capacity(partitions.len());
    for part in partitions {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let outcome = match mode {
            GcMode::Plan => plan_partition(root, part, now_ns, &pins),
            GcMode::Apply => collect_partition(root, part, now_ns, authority, &pins, cancel),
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

/// A collector session's pass, off the event loop: lists the session's
/// partitions, collects them and logs what it reclaimed. With
/// `purge_earlier_dates` it then purges the tombstones of `market`'s earlier
/// dates (module doc, "Tombstones").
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
