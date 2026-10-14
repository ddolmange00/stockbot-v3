//! Garbage collection of retired partitions (`stock_lake::retire`, lead 6e
//! 2026-10-15) — `stock-stream --lake-gc --retired`.
//!
//! A partition is retired when its rows moved to successor partitions (the
//! sec_nport year partitions after the filing-quarter migration,
//! `stock-filings nport-quarters retire`). Its marker is the owner-approved
//! deletion record; this pass removes its generations, `CURRENT` included,
//! through [`stock_lake::compaction::gc_retired_plan`] /
//! [`stock_lake::compaction::tombstone_retired_planned`], with the pins of the
//! runtime's authority (`runtime.sqlite`), exactly as [`crate::lake_gc`] takes
//! them:
//!
//! * the authority has an entry for the partition → its pinned generations
//!   stay (a pinned retired partition is never collected);
//! * it has **no entry** → the partition counts as unpinned. That is the
//!   retired rule and only the retired rule: the marker records the approval,
//!   a named read of the partition already refuses ([`stock_lake::LakeError::Retired`]),
//!   and a generation an open run is still reading is pinned by the authority
//!   anyway (`produce_lake_pins_with_reads`). Every partition that is not retired
//!   keeps [`crate::lake_gc`]'s "unknown = keep";
//! * no authority (`--runtime-db` absent or refused) → nothing is collected.
//!
//! Grace: [`RETIRED_GC_GRACE_NS`], the retired generation's measured from the
//! marker's `retired_at_ns`, an older one's from its own commit.
//!
//! The pass refuses to start — collecting nothing — when any marker's
//! `retired_generation` is no longer its partition's `CURRENT`: the lake
//! refuses commits to a retired partition, so a moved `CURRENT` means
//! something wrote around it.

use std::path::Path;
use std::time::Duration;

use stock_domain::sqlite::research::with_retention_lock_compatible;
use stock_lake::compaction::{
    DEFAULT_MIN_GRACE_NS, GcReport, GcRequest, gc_retired_plan, tombstone_retired_planned,
};
use stock_lake::layout;
use stock_lake::retire::{RetiredMarker, is_retired, read_marker};
use stock_runtime::lake_pins::LakePinEvidence;

use crate::error::StreamError;
use crate::lake_gc::{GcMode, PinAuthority, PlanPins, plan_pins};

const SECOND_NS: i64 = 1_000_000_000;

/// Reader grace of a retired partition: an hour after the retirement (a
/// reader that resolved `CURRENT` just before the marker finishes long before).
pub const RETIRED_GC_GRACE_NS: i64 = 60 * 60 * SECOND_NS;
/// How deep below a dataset a partition can sit (`source=…/period=…` is 2;
/// the deepest layout today, `market=…/tf=…/date=…/bucket=…`, is 4).
const MAX_DEPTH: usize = 5;

/// One retired partition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetiredPartition {
    /// Dataset below the lake root.
    pub dataset: String,
    /// Partition below the dataset.
    pub partition: String,
    /// Its marker.
    pub marker: RetiredMarker,
}

/// How the authority answered for one partition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinVerdict {
    /// An entry with pinned generations.
    Pinned,
    /// An entry with none.
    NonePinned,
    /// No entry — unpinned under the retired rule (module doc).
    UnknownRetired,
}

impl PinVerdict {
    /// The manifest code.
    pub fn code(self) -> &'static str {
        match self {
            PinVerdict::Pinned => "PINNED",
            PinVerdict::NonePinned => "NONE_PINNED",
            PinVerdict::UnknownRetired => "UNKNOWN_RETIRED",
        }
    }
}

/// What the pass did, or would do, to one retired partition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RetiredGc {
    /// Generations removed (apply) or that would be (plan).
    pub collected: Vec<u64>,
    /// Bytes of their data.
    pub bytes: u64,
    /// Kept for their grace.
    pub retained_in_grace: Vec<u64>,
    /// Kept for a pin.
    pub retained_pinned: Vec<u64>,
    /// Kept by the price-basis lineage or for an unreadable manifest.
    pub retained_other: Vec<u64>,
    /// The authority's answer, when it was asked.
    pub pins: Option<PinVerdict>,
    /// Whether `CURRENT` is gone after the pass (apply) — the last generation
    /// collected.
    pub current_removed: bool,
    /// Why the partition was not (fully) collected, when it was not.
    pub skipped: Option<String>,
}

/// Every retired partition below `<root>/<dataset>`, in path order. `dataset`
/// is one safe path component (`layout::check_name`), checked before anything
/// is joined or walked: an absolute path or `..` never reaches the walk (7th
/// safety audit F5).
///
/// # Errors
///
/// A dataset that is not one safe path component; a directory that exists and
/// cannot be listed; a marker that cannot be read
/// ([`stock_lake::LakeError::CorruptRetired`]).
pub fn retired_partitions(
    root: &Path,
    dataset: &str,
) -> Result<Vec<RetiredPartition>, StreamError> {
    layout::check_name("dataset", dataset)?;
    let mut found = Vec::new();
    let mut pending = vec![(root.join(dataset), Vec::<String>::new())];
    while let Some((dir, segments)) = pending.pop() {
        if !segments.is_empty() && is_retired(&dir) {
            let marker = read_marker(&dir)?.ok_or_else(|| StreamError::Io {
                path: dir.display().to_string(),
                kind: "RETIRED vanished while listing".to_string(),
            })?;
            found.push(RetiredPartition {
                dataset: dataset.to_string(),
                partition: segments.join("/"),
                marker,
            });
            continue;
        }
        if segments.len() >= MAX_DEPTH {
            continue;
        }
        for (name, is_dir) in layout::list_dir(&dir)? {
            if !is_dir
                || layout::RESERVED_SEGMENTS.contains(&name.as_str())
                || layout::parse_generation_dir(&name).is_some()
            {
                continue;
            }
            let mut child = segments.clone();
            child.push(name.clone());
            pending.push((dir.join(&name), child));
        }
    }
    found.sort_by(|a, b| a.partition.cmp(&b.partition));
    Ok(found)
}

/// The guard (module doc): every marker's generation is still its partition's
/// `CURRENT`, or the pass already removed `CURRENT`.
///
/// # Errors
///
/// [`StreamError::Config`] naming every partition whose `CURRENT` moved.
pub fn check_current(root: &Path, parts: &[RetiredPartition]) -> Result<(), StreamError> {
    let mut moved = Vec::new();
    for part in parts {
        let dir = layout::partition_dir(root, &part.dataset, &part.partition)?;
        match layout::read_current(&dir)? {
            Some(current) if current != part.marker.retired_generation => moved.push(format!(
                "{}/{}: CURRENT {current}, retired at {}",
                part.dataset, part.partition, part.marker.retired_generation
            )),
            _ => {}
        }
    }
    if moved.is_empty() {
        Ok(())
    } else {
        Err(StreamError::Config {
            field: "retired partitions",
            reason: format!(
                "CURRENT moved after the retirement — nothing collected: {}",
                moved.join("; ")
            ),
        })
    }
}

fn request<'a>(
    root: &'a Path,
    part: &'a RetiredPartition,
    now_ns: i64,
    pinned: &'a [u64],
) -> GcRequest<'a> {
    GcRequest {
        root,
        dataset: &part.dataset,
        partition: &part.partition,
        grace_ns: RETIRED_GC_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: i64::MAX,
        now_ns,
        pinned,
    }
}

fn note(out: &mut RetiredGc, report: &GcReport) {
    out.retained_in_grace = report.retained_in_grace.clone();
    out.retained_pinned = report.retained_pinned.clone();
    out.retained_other = report
        .retained_lineage
        .iter()
        .chain(&report.skipped_corrupt)
        .copied()
        .collect();
}

fn generation_bytes(root: &Path, part: &RetiredPartition, generations: &[u64]) -> u64 {
    let Ok(dir) = layout::partition_dir(root, &part.dataset, &part.partition) else {
        return 0;
    };
    generations
        .iter()
        .map(|generation| dir_bytes(&layout::generation_dir(&dir, *generation)))
        .sum()
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_bytes(&entry.path()),
            Ok(_) => entry.metadata().map_or(0, |m| m.len()),
            Err(_) => 0,
        })
        .sum()
}

/// The pinned generations of `part` under `pins`, and the verdict.
fn pinned_of(
    pins: &stock_runtime::lake_pins::LakePins,
    part: &RetiredPartition,
) -> (Vec<u64>, PinVerdict) {
    match pins.pinned(&part.dataset, &part.partition) {
        Some([]) => (Vec::new(), PinVerdict::NonePinned),
        Some(pinned) => (pinned.to_vec(), PinVerdict::Pinned),
        None => (Vec::new(), PinVerdict::UnknownRetired),
    }
}

/// Runs the pass over `parts` (after [`check_current`]): a plan touches
/// nothing; an apply tombstones under the partition lock and `runtime.sqlite`'s
/// retention lock with the pins read inside it, then deletes after both.
///
/// # Errors
///
/// The guard's refusal; one partition's failure is its `skipped`, never the
/// end of the pass.
pub fn run_retired(
    root: &Path,
    parts: &[RetiredPartition],
    now_ns: i64,
    authority: &PinAuthority,
    mode: GcMode,
) -> Result<Vec<(RetiredPartition, RetiredGc)>, StreamError> {
    check_current(root, parts)?;
    let pins = plan_pins(authority);
    let mut results = Vec::with_capacity(parts.len());
    for part in parts {
        let mut out = RetiredGc::default();
        let (pinned, verdict) = match &pins {
            PlanPins::Pins(pins) => pinned_of(pins, part),
            PlanPins::Refused(reason) => {
                out.skipped = Some(reason.clone());
                results.push((part.clone(), out));
                continue;
            }
            PlanPins::NotNeeded => {
                out.skipped = Some("no pin authority".to_string());
                results.push((part.clone(), out));
                continue;
            }
        };
        out.pins = Some(verdict);
        let plan = match gc_retired_plan(&request(root, part, now_ns, &pinned)) {
            Ok(plan) => plan,
            Err(error) => {
                out.skipped = Some(format!("lake refused: {error}"));
                results.push((part.clone(), out));
                continue;
            }
        };
        note(&mut out, &plan);
        if mode == GcMode::Plan {
            out.bytes = generation_bytes(root, part, &plan.collected);
            out.collected = plan.collected;
            results.push((part.clone(), out));
            continue;
        }
        let PinAuthority::Runtime(db) = authority else {
            out.skipped = Some("no pin authority".to_string());
            results.push((part.clone(), out));
            continue;
        };
        match apply_one(root, part, now_ns, db, &plan.collected) {
            Ok((report, bytes, verdict)) => {
                out.pins = Some(verdict);
                // The plan's pinned generations were never planned; the
                // rename's are those pinned since the plan.
                out.retained_pinned.extend(&report.retained_pinned);
                out.retained_pinned.sort_unstable();
                out.retained_pinned.dedup();
                out.collected = report.collected;
                out.bytes = bytes;
                let dir = layout::partition_dir(root, &part.dataset, &part.partition)?;
                out.current_removed = !layout::current_path(&dir).exists();
            }
            Err(reason) => out.skipped = Some(reason),
        }
        results.push((part.clone(), out));
    }
    Ok(results)
}

/// The apply of one partition's plan: the renames under both locks, the
/// deletion after. Returns the finished report, the bytes removed and the
/// authority's verdict at the rename.
fn apply_one(
    root: &Path,
    part: &RetiredPartition,
    now_ns: i64,
    db: &Path,
    planned: &[u64],
) -> Result<(GcReport, u64, PinVerdict), String> {
    let sweep = with_retention_lock_compatible(
        db,
        Duration::from_millis(stock_domain::sqlite::BUSY_TIMEOUT_MS),
        |rows| -> Result<_, String> {
            let pins = LakePinEvidence::from_rows(rows)
                .and_then(|evidence| evidence.produce())
                .map_err(|error| format!("pin authority refused: {error}"))?;
            let (pinned, verdict) = pinned_of(&pins, part);
            tombstone_retired_planned(&request(root, part, now_ns, &pinned), planned)
                .map(|sweep| (sweep, verdict))
                .map_err(|error| format!("lake refused: {error}"))
        },
    )
    .map_err(|error| format!("runtime db unavailable: {error}"))??;
    let (sweep, verdict) = sweep;
    let bytes = generation_bytes(root, part, sweep.tombstoned());
    let report = sweep
        .finish()
        .map_err(|error| format!("deletion failed: {error}"))?;
    Ok((report, bytes, verdict))
}
