//! Golden: compaction and garbage collection.
//!
//! The duplicate that compaction exists to collapse is a **bar revision**
//! (`IMP-50-DATA.md` §8): a late tick inside the grace window re-issues the same
//! `instrument_id + ts_ns` as `revision + 1`, so the commit key is the full
//! identity `instrument_id + ts_ns + revision` — three revisions are three
//! legitimate rows — while the *effective* bar is one row per
//! `instrument_id + ts_ns` and the **highest revision wins**, not whichever row
//! the writer happened to append last.

mod common;

use common::{
    COMPACT_KEY, DATASET, PARTITION, REVISION_COLUMN, TempRoot, bar, bars_batch, current,
    gc_request, generation_dirs, manifest_entries, partition_dir, recover_partition, request,
    rows_of, run_gc,
};
use stock_lake::commit::commit_partition;
use stock_lake::compaction::{
    GcRequest, MaintenanceFailPoint, TieBreak, compact, compact_with, gc_deferred, gc_with,
    plan_tombstone_purge, purge_tombstones,
};
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};

const REVISION: &str = "krx:rev-20260920";

fn revisions() -> Vec<String> {
    vec![REVISION.to_string()]
}

fn tie_break() -> TieBreak<'static> {
    TieBreak::MaxColumn(REVISION_COLUMN)
}

/// Builds three generations, the last of which carries three revisions of the
/// same bar — and deliberately puts the winning revision *before* a lower one in
/// input order, so "last row wins" and "highest revision wins" cannot pass by
/// coincidence.
fn seed_three_generations(root: &std::path::Path) {
    let revisions = revisions();
    let gen1 = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(root, &gen1, 0, "ingest-kr", &revisions)).expect("generation 1");

    let gen2 = [bars_batch(&[
        bar("KRX:005930", 1, 70_000, 0),
        bar("KRX:005930", 1, 70_100, 1),
    ])];
    commit_partition(&request(root, &gen2, 1, "ingest-kr", &revisions)).expect("generation 2");

    let gen3 = [
        bars_batch(&[
            bar("KRX:005930", 1, 70_000, 0),
            bar("KRX:005930", 1, 70_300, 2),
        ]),
        bars_batch(&[
            bar("KRX:005930", 1, 70_100, 1),
            bar("KRX:000660", 1, 180_000, 0),
        ]),
    ];
    commit_partition(&request(root, &gen3, 2, "ingest-kr", &revisions)).expect("generation 3");
}

/// Three revisions in, one row out — the highest, not the last.
#[test]
fn compaction_keeps_the_highest_revision() {
    let root = TempRoot::new("compact-dedupe");
    seed_three_generations(root.path());

    let before = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(before.generation, 3);
    assert_eq!(before.num_rows(), 4);

    let report = compact(
        root.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        tie_break(),
        "compactor",
    )
    .expect("compact once");
    assert_eq!(report.manifest.generation(), 4);
    assert_eq!(
        report.manifest.files().len(),
        1,
        "compaction merges to one file"
    );
    assert_eq!(report.rows_in, 4);
    assert_eq!(report.rows_out, 2);
    assert!(
        report.below_min_file_bytes,
        "a two row partition is far under MIN_FILE_BYTES and says so"
    );
    assert_eq!(report.manifest.schema_version(), common::SCHEMA_VERSION);
    assert_eq!(
        report.manifest.source_revisions(),
        revisions(),
        "provenance of the compacted generation is the provenance it came from"
    );
    assert_eq!(report.manifest.writer_id(), "compactor");

    let after = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(after.generation, 4);
    assert_eq!(
        rows_of(&after.batches),
        vec![
            ("KRX:005930".to_string(), 1, 70_300, 2),
            ("KRX:000660".to_string(), 1, 180_000, 0),
        ],
        "first occurrence keeps the position, the highest revision supplies the values"
    );

    // The generation it replaced is still on disk: gc decides when it goes.
    assert_eq!(
        generation_dirs(root.path()),
        vec!["gen-1", "gen-2", "gen-3", "gen-4"]
    );
}

/// `TieBreak::LastRow` is the other rule, and it is genuinely different: on the
/// same input it keeps revision 1, which arrived last.
#[test]
fn last_row_and_max_column_are_different_rules() {
    let root = TempRoot::new("compact-tiebreak");
    seed_three_generations(root.path());

    let report = compact(
        root.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        TieBreak::LastRow,
        "compactor",
    )
    .expect("compact with last-row");
    assert_eq!(report.rows_out, 2);

    let after = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(
        rows_of(&after.batches),
        vec![
            ("KRX:005930".to_string(), 1, 70_100, 1),
            ("KRX:000660".to_string(), 1, 180_000, 0),
        ],
        "last row in input order, which here is revision 1"
    );
}

/// Compaction is deterministic: the same input compacted in two independent
/// lakes produces a byte-identical Parquet file.
#[test]
fn compaction_is_deterministic_across_lakes() {
    let left = TempRoot::new("compact-det-a");
    let right = TempRoot::new("compact-det-b");
    seed_three_generations(left.path());
    seed_three_generations(right.path());

    let a = compact(
        left.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        tie_break(),
        "compactor",
    )
    .expect("compact a");
    let b = compact(
        right.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        tie_break(),
        "compactor",
    )
    .expect("compact b");

    assert_eq!(
        a.manifest.files()[0].sha256(),
        b.manifest.files()[0].sha256(),
        "same rows in the same order must encode to the same bytes"
    );
    assert_eq!(a.manifest.files()[0].bytes(), b.manifest.files()[0].bytes());
    assert_eq!(a.rows_out, b.rows_out);

    // Only `committed_at_ns` differs, so the manifest digests must not match.
    assert_ne!(a.manifest.manifest_sha256(), b.manifest.manifest_sha256());
}

/// Compacting an already compacted generation changes nothing but the
/// generation number.
#[test]
fn compaction_is_idempotent() {
    let root = TempRoot::new("compact-idempotent");
    seed_three_generations(root.path());

    let first = compact(
        root.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        tie_break(),
        "compactor",
    )
    .expect("compact once");
    let second = compact(
        root.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        tie_break(),
        "compactor",
    )
    .expect("compact twice");

    assert_eq!(
        second.manifest.generation(),
        first.manifest.generation() + 1
    );
    assert_eq!(
        second.manifest.files()[0].sha256(),
        first.manifest.files()[0].sha256()
    );
    assert_eq!(second.rows_in, first.rows_out);
    assert_eq!(second.rows_out, first.rows_out);
}

/// Compaction refuses to run when part of the current generation cannot be read:
/// rewriting the partition would make the loss permanent and invisible.
#[test]
fn compaction_refuses_to_run_over_a_damaged_generation() {
    let root = TempRoot::new("compact-damaged");
    seed_three_generations(root.path());

    let generation_dir = layout::generation_dir(&partition_dir(root.path()), 3);
    std::fs::write(generation_dir.join("part-0001.parquet"), b"not parquet").expect("damage");

    let err = compact(
        root.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        tie_break(),
        "compactor",
    )
    .expect_err("a damaged generation must block compaction");
    let LakeError::CompactionBlocked {
        generation,
        quarantined,
    } = &err
    else {
        panic!("expected CompactionBlocked, got {err}");
    };
    assert_eq!(*generation, 3);
    assert_eq!(quarantined.len(), 1);
    assert_eq!(current(root.path()), Some(3), "nothing was committed");
}

/// Compacting a partition that was never committed to is not an empty success.
#[test]
fn compaction_of_an_uncommitted_partition_is_refused() {
    let root = TempRoot::new("compact-uncommitted");
    let err = compact(
        root.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        tie_break(),
        "compactor",
    )
    .expect_err("nothing to compact");
    assert!(matches!(err, LakeError::NotCommitted { .. }), "{err}");
}

/// A crash between the compacted commit and the caller's acknowledgement leaves
/// a complete, durable generation: recovery has nothing to undo.
#[test]
fn a_crash_after_the_compacted_commit_leaves_it_committed() {
    let root = TempRoot::new("compact-crash-commit");
    seed_three_generations(root.path());

    let err = compact_with(
        root.path(),
        DATASET,
        PARTITION,
        &COMPACT_KEY,
        tie_break(),
        "compactor",
        MaintenanceFailPoint::AfterNewGenCommit,
    )
    .expect_err("no acknowledgement");
    assert!(
        matches!(
            err,
            LakeError::MaintenanceFailPointTriggered(MaintenanceFailPoint::AfterNewGenCommit)
        ),
        "{err}"
    );

    assert_eq!(current(root.path()), Some(4));
    let report = recover_partition(root.path()).expect("recover");
    assert!(report.is_clean(), "{report:?}");
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 4);
    assert_eq!(outcome.num_rows(), 2);
    assert!(outcome.quarantined.is_empty());

    // The fail point that belongs to gc is refused here rather than ignored.
    assert!(matches!(
        compact_with(
            root.path(),
            DATASET,
            PARTITION,
            &COMPACT_KEY,
            tie_break(),
            "compactor",
            MaintenanceFailPoint::AfterTombstoneRename,
        ),
        Err(LakeError::InvalidArgument { .. })
    ));
}

/// A crash between gc's tombstone rename and its delete leaves a generation no
/// reader follows; recovery removes the data the tombstone already disowned.
#[test]
fn a_crash_after_the_tombstone_rename_is_finished_by_recovery() {
    let root = TempRoot::new("compact-crash-tombstone");
    seed_three_generations(root.path());
    let now = read_manifest_at(root.path(), DATASET, PARTITION, 3)
        .expect("manifest 3")
        .committed_at_ns()
        + 3_600_000_000_000;

    let err = gc_with(
        &gc_request(root.path(), common::MIN_GRACE_NS, now),
        MaintenanceFailPoint::AfterTombstoneRename,
    )
    .expect_err("crash mid tombstone");
    assert!(
        matches!(
            err,
            LakeError::MaintenanceFailPointTriggered(MaintenanceFailPoint::AfterTombstoneRename)
        ),
        "{err}"
    );
    assert!(
        manifest_entries(root.path()).contains(&"gen-0000000001.json.tombstone".to_string()),
        "the manifest was disowned"
    );
    assert!(
        layout::generation_dir(&partition_dir(root.path()), 1).exists(),
        "its data is still on disk"
    );

    let report = recover_partition(root.path()).expect("recover");
    assert_eq!(report.removed_tombstoned_generations, vec![1]);
    assert!(!layout::generation_dir(&partition_dir(root.path()), 1).exists());
    assert_eq!(current(root.path()), Some(3));

    // The fail point that belongs to compaction is refused here.
    assert!(matches!(
        gc_with(
            &gc_request(root.path(), common::MIN_GRACE_NS, now),
            MaintenanceFailPoint::AfterNewGenCommit
        ),
        Err(LakeError::InvalidArgument { .. })
    ));
}

/// gc before the grace window expires collects nothing.
#[test]
fn gc_inside_the_grace_window_collects_nothing() {
    let root = TempRoot::new("gc-grace");
    seed_three_generations(root.path());
    let committed_at = read_manifest_at(root.path(), DATASET, PARTITION, 1)
        .expect("manifest 1")
        .committed_at_ns();

    let report = run_gc(&gc_request(
        root.path(),
        3_600_000_000_000,
        committed_at + 1,
    ))
    .expect("gc");
    assert!(report.collected.is_empty(), "{report:?}");
    assert_eq!(report.retained_in_grace, vec![1, 2]);
    assert_eq!(report.current, Some(3));
    assert_eq!(
        generation_dirs(root.path()),
        vec!["gen-1", "gen-2", "gen-3"]
    );
}

/// After the grace window the superseded generations go, the committed one stays
/// and the manifest is tombstoned rather than deleted.
#[test]
fn gc_after_the_grace_window_collects_only_superseded_generations() {
    let root = TempRoot::new("gc-collect");
    seed_three_generations(root.path());
    let now = read_manifest_at(root.path(), DATASET, PARTITION, 3)
        .expect("manifest 3")
        .committed_at_ns()
        + 3_600_000_000_000;

    let report = run_gc(&gc_request(root.path(), common::MIN_GRACE_NS, now)).expect("gc");
    assert_eq!(report.collected, vec![1, 2]);
    assert!(report.retained_in_grace.is_empty());
    assert!(report.retained_pinned.is_empty());
    assert!(report.skipped_uncommitted.is_empty());
    assert!(report.skipped_corrupt.is_empty());

    assert_eq!(generation_dirs(root.path()), vec!["gen-3"]);
    assert_eq!(
        manifest_entries(root.path()),
        vec![
            "gen-0000000001.json.tombstone",
            "gen-0000000002.json.tombstone",
            "gen-0000000003.json",
        ]
    );

    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 3);
    assert_eq!(outcome.num_rows(), 4);
    assert!(outcome.quarantined.is_empty());

    let again = run_gc(&gc_request(root.path(), common::MIN_GRACE_NS, now)).expect("gc twice");
    assert!(again.collected.is_empty(), "{again:?}");
}

/// GPT-AUTO-CHECK 0065-A P1-2: the pin authority's caller decides under the
/// `runtime.sqlite` write lock, and must not hold it across directory
/// deletion. `gc_deferred` does the decision and the manifest renames only —
/// the generations are unreachable from that instant, their data still on disk
/// — and `finish` deletes later, reaching exactly the report `gc` would have.
#[test]
fn deferred_gc_tombstones_first_and_deletes_only_at_finish() {
    let root = TempRoot::new("gc-deferred");
    seed_three_generations(root.path());
    let now = read_manifest_at(root.path(), DATASET, PARTITION, 3)
        .expect("manifest 3")
        .committed_at_ns()
        + 3_600_000_000_000;
    let request = GcRequest {
        pinned: &[1],
        ..gc_request(root.path(), common::MIN_GRACE_NS, now)
    };

    let sweep = gc_deferred(&request).expect("decide and tombstone");
    assert_eq!(sweep.tombstoned(), [2]);
    assert!(sweep.report().collected.is_empty());
    assert_eq!(sweep.report().retained_pinned, vec![1]);
    assert_eq!(
        generation_dirs(root.path()),
        vec!["gen-1", "gen-2", "gen-3"],
        "no directory is deleted before finish"
    );
    assert_eq!(
        manifest_entries(root.path()),
        vec![
            "gen-0000000001.json",
            "gen-0000000002.json.tombstone",
            "gen-0000000003.json",
        ]
    );

    let report = sweep.finish().expect("sweep");
    assert_eq!(report.collected, vec![2]);
    assert_eq!(report.retained_pinned, vec![1]);
    assert_eq!(generation_dirs(root.path()), vec!["gen-1", "gen-3"]);

    // Same verdicts as the one-phase gc on an identical lake.
    let twin = TempRoot::new("gc-deferred-twin");
    seed_three_generations(twin.path());
    let one_phase = run_gc(&GcRequest {
        root: twin.path(),
        ..request
    })
    .expect("gc");
    assert_eq!(one_phase.collected, report.collected);
    assert_eq!(one_phase.retained_pinned, report.retained_pinned);

    // A sweep abandoned after its renames leaves data recovery removes.
    let crashed = TempRoot::new("gc-deferred-crash");
    seed_three_generations(crashed.path());
    let abandoned = gc_deferred(&GcRequest {
        root: crashed.path(),
        ..request
    })
    .expect("tombstone");
    drop(abandoned);
    let recovered = recover_partition(crashed.path()).expect("recover");
    assert_eq!(recovered.removed_tombstoned_generations, vec![2]);
    assert_eq!(generation_dirs(crashed.path()), vec!["gen-1", "gen-3"]);
}

/// 2026-10-30: a streaming writer's partition took a generation every few
/// seconds and gc left a tombstone per collected one. A sweep finished with
/// `finish_removing_tombstones` leaves none — the manifest is a tombstone only
/// between its rename and the data deletion — with the collection, the
/// committed generation and the numbering exactly as before. A crash after
/// the data deletion and before the tombstone's removal leaves a tombstone
/// with no data: nothing for recovery, all for the age purge.
#[test]
fn a_sweep_removing_tombstones_leaves_none_and_a_crash_in_between_is_purged() {
    let root = TempRoot::new("gc-no-tombstones");
    seed_three_generations(root.path());
    let now = read_manifest_at(root.path(), DATASET, PARTITION, 3)
        .expect("manifest 3")
        .committed_at_ns()
        + 3_600_000_000_000;
    let gc_req = gc_request(root.path(), common::MIN_GRACE_NS, now);

    let sweep = gc_deferred(&gc_req).expect("decide and tombstone");
    assert_eq!(sweep.tombstoned(), [1, 2]);
    let report = sweep.finish_removing_tombstones().expect("sweep");
    assert_eq!(report.collected, vec![1, 2]);
    assert_eq!(generation_dirs(root.path()), vec!["gen-3"]);
    assert_eq!(manifest_entries(root.path()), vec!["gen-0000000003.json"]);
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!((outcome.generation, outcome.num_rows()), (3, 4));
    assert!(outcome.quarantined.is_empty());
    let recovered = recover_partition(root.path()).expect("recover");
    assert!(recovered.is_clean(), "{recovered:?}");
    let next = [bars_batch(&[bar("KRX:005930", 2, 70_400, 0)])];
    let manifest = commit_partition(&request(root.path(), &next, 3, "ingest-kr", &revisions()))
        .expect("the next commit");
    assert_eq!(manifest.generation(), 4, "numbering goes on from CURRENT");

    // The one-phase gc on a twin collects the same and keeps its tombstones.
    let twin = TempRoot::new("gc-no-tombstones-twin");
    seed_three_generations(twin.path());
    let one_phase = run_gc(&GcRequest {
        root: twin.path(),
        ..gc_req
    })
    .expect("gc");
    assert_eq!(one_phase.collected, report.collected);
    assert_eq!(
        manifest_entries(twin.path()),
        vec![
            "gen-0000000001.json.tombstone",
            "gen-0000000002.json.tombstone",
            "gen-0000000003.json",
        ]
    );

    // Crash after the data went, before the tombstones did.
    let crashed = TempRoot::new("gc-no-tombstones-crash");
    seed_three_generations(crashed.path());
    let abandoned = gc_deferred(&GcRequest {
        root: crashed.path(),
        ..gc_req
    })
    .expect("tombstone");
    for generation in abandoned.tombstoned() {
        std::fs::remove_dir_all(layout::generation_dir(
            &partition_dir(crashed.path()),
            *generation,
        ))
        .expect("the data goes");
    }
    drop(abandoned);
    let recovered = recover_partition(crashed.path()).expect("recover");
    assert!(
        recovered.is_clean(),
        "a tombstone without data is nothing to recover: {recovered:?}"
    );
    let plan = plan_tombstone_purge(crashed.path(), DATASET, PARTITION, 0, now).expect("plan");
    assert_eq!(plan.purgeable, vec![1, 2]);
    assert!(plan.kept_with_data.is_empty() && plan.kept_young.is_empty());
    assert!(plan.bytes > 0);
    assert_eq!(
        purge_tombstones(crashed.path(), DATASET, PARTITION, &plan.purgeable).expect("purge"),
        vec![1, 2]
    );
    assert_eq!(
        manifest_entries(crashed.path()),
        vec!["gen-0000000003.json"]
    );
}

/// A pinned generation survives its grace window, because a replay is still
/// pointing at it.
#[test]
fn pinned_generations_survive_gc() {
    let root = TempRoot::new("gc-pinned");
    seed_three_generations(root.path());
    let now = read_manifest_at(root.path(), DATASET, PARTITION, 3)
        .expect("manifest 3")
        .committed_at_ns()
        + 3_600_000_000_000;

    let request = GcRequest {
        pinned: &[2],
        ..gc_request(root.path(), common::MIN_GRACE_NS, now)
    };
    let report = run_gc(&request).expect("gc");
    assert_eq!(report.collected, vec![1]);
    assert_eq!(report.retained_pinned, vec![2]);
    assert_eq!(generation_dirs(root.path()), vec!["gen-2", "gen-3"]);

    let pinned = read_manifest_at(root.path(), DATASET, PARTITION, 2).expect("pinned manifest");
    assert_eq!(pinned.generation(), 2);
    let file =
        layout::generation_dir(&partition_dir(root.path()), 2).join(pinned.files()[0].path());
    assert!(file.exists());
}

/// A manifest gc cannot read has no readable age, so its data cannot be shown to
/// be unreachable. It is reported and stepped over, and the sweep continues.
#[test]
fn gc_reports_corrupt_manifests_and_keeps_going() {
    let root = TempRoot::new("gc-corrupt");
    seed_three_generations(root.path());
    let now = read_manifest_at(root.path(), DATASET, PARTITION, 3)
        .expect("manifest 3")
        .committed_at_ns()
        + 3_600_000_000_000;

    std::fs::write(
        layout::manifest_path(&partition_dir(root.path()), 1),
        b"{\"dataset\": \"bars\"",
    )
    .expect("corrupt manifest 1");

    let report = run_gc(&gc_request(root.path(), common::MIN_GRACE_NS, now)).expect("gc");
    assert_eq!(report.skipped_corrupt, vec![1]);
    assert_eq!(report.collected, vec![2], "generation 2 is still swept");
    assert!(
        layout::generation_dir(&partition_dir(root.path()), 1).exists(),
        "unreadable does not mean deletable"
    );
}

/// A generation ahead of `CURRENT` belongs to recovery, not to gc: deleting it
/// here would race a writer that is one rename away from publishing it.
#[test]
fn gc_leaves_uncommitted_generations_to_recovery() {
    let root = TempRoot::new("gc-uncommitted");
    let revisions = revisions();
    let seed = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &revisions))
        .expect("generation 1");
    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    stock_lake::commit::commit_partition_with(
        &request(root.path(), &second, 1, "ingest-kr", &revisions),
        stock_lake::FailPoint::AfterManifestRename,
    )
    .expect_err("crash before CURRENT");

    let report = run_gc(&gc_request(root.path(), common::MIN_GRACE_NS, i64::MAX)).expect("gc");
    assert_eq!(report.skipped_uncommitted, vec![2]);
    assert!(report.collected.is_empty());
    assert!(
        layout::generation_dir(&partition_dir(root.path()), 2).exists(),
        "gc must not delete a generation a writer may still publish"
    );
}

/// Quarantined output has its own grace window, and evidence gc cannot date is
/// never collected.
#[test]
fn quarantine_is_collected_only_after_its_own_grace() {
    let root = TempRoot::new("gc-quarantine");
    let revisions = revisions();
    let seed = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &revisions)).expect("gen 1");
    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    commit_partition(&request(root.path(), &second, 1, "ingest-kr", &revisions)).expect("gen 2");
    let stale = [bars_batch(&[bar("KRX:000660", 2, 180_000, 0)])];
    commit_partition(&request(root.path(), &stale, 1, "rogue-writer", &revisions))
        .expect_err("stale writer");

    let quarantined = common::quarantine_entries(root.path());
    assert_eq!(quarantined.len(), 1);

    // Inside the grace window.
    let now = layout::now_ns().expect("clock");
    let keep = GcRequest {
        quarantine_grace_ns: 3_600_000_000_000,
        ..gc_request(root.path(), i64::MAX, now)
    };
    let report = run_gc(&keep).expect("gc");
    assert_eq!(report.retained_quarantine, quarantined);
    assert!(report.collected_quarantine.is_empty());

    // Past it.
    let sweep = GcRequest {
        quarantine_grace_ns: 0,
        now_ns: now + 3_600_000_000_000,
        ..gc_request(root.path(), i64::MAX, now)
    };
    let report = run_gc(&sweep).expect("gc");
    assert_eq!(report.collected_quarantine, quarantined);
    assert!(common::quarantine_entries(root.path()).is_empty());

    // Evidence that cannot be dated is kept whatever the grace window says.
    let orphan = partition_dir(root.path())
        .join(layout::QUARANTINE_DIR)
        .join("undated-writer-1-0");
    std::fs::create_dir_all(&orphan).expect("orphan quarantine");
    let report = run_gc(&sweep).expect("gc");
    assert_eq!(report.retained_quarantine, vec!["undated-writer-1-0"]);
    assert!(orphan.exists());
}

/// gc will not run without a reader-safety floor, and will not run below it.
///
/// A reader resolves `CURRENT` and *then* opens the files its manifest names.
/// `grace_ns` is the width of that window; setting it to zero means "delete the
/// files a reader has already committed to reading", so it is refused rather
/// than honoured.
#[test]
fn gc_refuses_to_run_without_a_reader_safety_floor() {
    let root = TempRoot::new("gc-floor");
    seed_three_generations(root.path());
    let now = read_manifest_at(root.path(), DATASET, PARTITION, 3)
        .expect("manifest 3")
        .committed_at_ns()
        + 3_600_000_000_000;

    let no_floor = GcRequest {
        min_grace_ns: 0,
        ..gc_request(root.path(), common::MIN_GRACE_NS, now)
    };
    let err = run_gc(&no_floor).expect_err("a zero floor is not a grace period");
    assert!(
        matches!(&err, LakeError::InvalidArgument { field, .. } if field == "min_grace_ns"),
        "{err}"
    );

    let below = GcRequest {
        grace_ns: common::MIN_GRACE_NS - 1,
        ..gc_request(root.path(), common::MIN_GRACE_NS, now)
    };
    let err = run_gc(&below).expect_err("grace below the floor");
    assert!(
        matches!(&err, LakeError::InvalidArgument { field, .. } if field == "grace_ns"),
        "{err}"
    );

    // Neither refusal touched anything.
    assert_eq!(
        generation_dirs(root.path()),
        vec!["gen-1", "gen-2", "gen-3"]
    );
    assert_eq!(common::MIN_GRACE_NS, 60_000_000_000, "the floor is 60s");
}

/// A reader that resolved a generation gc then collected does not panic and does
/// not silently return a short partition: every missing file is reported.
#[test]
fn a_reader_racing_gc_gets_missing_reported_not_hidden() {
    let root = TempRoot::new("gc-reader-race");
    seed_three_generations(root.path());

    // The reader resolves generation 1 and holds its manifest — this is the
    // in-flight state the grace window exists to protect.
    let resolved = read_manifest_at(root.path(), DATASET, PARTITION, 1).expect("manifest 1");
    let resolved_bytes = common::manifest_bytes(root.path(), 1);
    let files: Vec<String> = resolved
        .files()
        .iter()
        .map(|file| file.path().to_string())
        .collect();
    assert!(!files.is_empty());

    let now = read_manifest_at(root.path(), DATASET, PARTITION, 3)
        .expect("manifest 3")
        .committed_at_ns()
        + 3_600_000_000_000;
    let report = run_gc(&gc_request(root.path(), common::MIN_GRACE_NS, now)).expect("gc");
    assert!(report.collected.contains(&1));

    // gc tombstones the manifest before deleting data, so the next reader to
    // resolve generation 1 is told loudly that it is gone.
    let err = read_manifest_at(root.path(), DATASET, PARTITION, 1)
        .expect_err("the tombstoned generation is not silently empty");
    assert!(
        matches!(err, LakeError::ManifestMissing { generation: 1, .. }),
        "{err}"
    );
    for file in &files {
        assert!(
            !layout::generation_dir(&partition_dir(root.path()), 1)
                .join(file)
                .exists()
        );
    }

    // Reconstruct the already-resolved reader's view — its manifest, its
    // generation — and read through it. The rows are gone; what matters is that
    // the outcome says so instead of returning a clean empty partition.
    std::fs::write(
        layout::manifest_path(&partition_dir(root.path()), 1),
        &resolved_bytes,
    )
    .expect("restore the reader's resolved manifest");
    std::fs::write(layout::current_path(&partition_dir(root.path())), b"1")
        .expect("the reader's resolved generation");

    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 1);
    assert!(outcome.batches.is_empty());
    assert_eq!(outcome.quarantined.len(), files.len());
    for entry in &outcome.quarantined {
        assert_eq!(entry.reason, stock_lake::QuarantineReason::Missing);
        assert!(entry.path.starts_with("gen-1/"), "{}", entry.path);
    }
}
