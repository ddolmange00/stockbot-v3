//! `stock-lake` — atomic Parquet generation commit for the canonical lake
//! (S8 E-1, `plan/S8.md` §E · `plan/impl/IMP-50-DATA.md` §5~§7 · IN-0014 P0-5 ·
//! IN-0068 · IN-0069 · IN-0070).
//!
//! # What this crate owns
//!
//! One question: **what is the committed content of a partition right now?**
//! The answer is a single file, `CURRENT`, and the manifest it names. Everything
//! else on disk — temp output, orphaned generation directories, a generation
//! from a writer that crashed one rename short of publishing — is invisible by
//! construction, because a reader never lists directories.
//!
//! ```text
//!  commit_partition ──┐
//!                     │  _lock → temp parquet → sync → sha256 → reserve gen-<n>
//!                     │       → gen-<n>/ → manifest → CURRENT
//!                     ▼
//!               CURRENT = n        ◀── the only visibility switch
//!                     │
//!  read_partition ────┤  CURRENT → manifest → exactly those files
//!  recover ───────────┤  delete everything CURRENT can never reach
//!  compact ───────────┤  read current → collapse duplicate keys → commit as n+1
//!  gc ────────────────┘  tombstone + delete generations past their grace window
//! ```
//!
//! # Five entry points
//!
//! | function | question it answers |
//! |---|---|
//! | [`commit::commit_partition`] | make these batches the next generation, or change nothing |
//! | [`reader::read_partition`] | what is committed, and which files could not be trusted |
//! | [`recover::recover`] | after a crash, what on disk can no longer be reached |
//! | [`compaction::compact`] | rewrite the current generation with duplicates collapsed |
//! | [`compaction::gc`] | delete superseded generations that are past their grace window |
//!
//! Beside them: [`reader::visit_partition`] reads a partition one batch at a
//! time with [`reader::read_partition`]'s checks (a reader that must not hold a
//! whole partition), and [`retire::retire_partition`] closes a partition whose
//! rows moved to successors, or were deleted under a source's terms
//! ([`retire::RetireCause`]) — named reads and commits refuse it, listing
//! readers skip it ([`retire::is_retired`]), and [`compaction::gc_retired`]
//! collects it, `CURRENT` included.
//!
//! Every reader of a daily `bars` partition reads it through
//! [`d1_session::read_d1_partition`] (or [`d1_session::normalize_outcome`]):
//! one bar per instrument and session date, the exchange print over migrated
//! history, two disagreeing prints of a session = unknown. Every reader of the
//! official values beside those bars (`daily_values.v1`) reads them through
//! [`daily_values::DailyValueBook`]: the highest revision knowable at an
//! instant.
//!
//! # Invariants
//!
//! * A `schema_version` **resolves to an Arrow schema** ([`schema`]); writer and
//!   reader both compare the data against it, and an unknown version is refused
//!   rather than read.
//! * One writer per partition, enforced by `_lock` **and** by an atomic
//!   `create_new` reservation of the generation number.
//! * Nothing is deleted that this crate did not write. A refused writer's output
//!   moves to `_quarantine/`; an unrecognised name is reported, not removed.
//!
//! # Non-goals in this slice
//!
//! Provider ingestion, the `observe` JSON migration, HOT stream aggregation and
//! the cache-coherence rules of IN-0068 are the rest of S8 E. This crate has no
//! async runtime, no background thread and no clock other than the one it reads
//! for `committed_at_ns` and the lock body.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod analysis_schema;
pub mod commit;
pub mod compaction;
pub mod d1_session;
pub mod daily_values;
pub mod error;
pub mod investor_flows;
pub mod lane_cuts;
pub mod layout;
pub mod manifest;
pub mod opens;
pub mod options_chain;
pub mod price_basis;
pub mod reader;
pub mod recover;
pub mod regular_session_values;
pub mod retire;
pub mod schema;
pub mod session_deltas;
pub mod volume_profiles;

pub use commit::{
    CommitRequest, FailPoint, HEARTBEAT_ROWS, commit_partition, commit_partition_locked,
    commit_partition_recovering, commit_partition_with,
};
pub use compaction::{
    CompactionReport, DEFAULT_MIN_GRACE_NS, DeferredSweep, GcLimits, GcReport, GcRequest,
    MaintenanceFailPoint, TieBreak, TombstonePlan, compact, compact_with, gc, gc_deferred, gc_plan,
    gc_retired, gc_retired_plan, gc_with, plan_tombstone_purge, purge_tombstones,
    tombstone_planned, tombstone_retired_planned,
};
pub use error::LakeError;
pub use layout::PartitionLock;
pub use manifest::{FileEntry, GenerationManifest, ManifestDraft};
pub use reader::{
    GenerationFiles, Quarantine, QuarantineReason, ReadOutcome, StringEq, VISIT_BATCH_ROWS,
    VerifiedFiles, Verify, VisitError, VisitOutcome, read_files_where, read_generation,
    read_partition, read_partition_where, verified_files, visit_partition,
};
pub use recover::{HolderLiveness, RecoveryReport, install_liveness_probe, recover};
pub use retire::{
    RETIRED_SCHEMA, RetireCause, RetireRequest, RetiredMarker, is_retired, retire_partition,
};
