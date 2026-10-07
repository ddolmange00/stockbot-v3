//! Golden: gc for a streaming writer's partitions — retention measured from
//! the supersession, a plan that touches nothing, and an apply of that plan in
//! chunks that holds the partition lock for renames only.
//!
//! A streaming partition is a snapshot generation every few seconds. Its gc
//! runs between those commits, so it must (a) never take the generation a
//! reader resolved just before the last commit, however old that generation's
//! own commit is, (b) select without the lock the writer waits on, and (c)
//! remove exactly what the plan named.

mod common;

use std::path::Path;

use common::{
    DATASET, PARTITION, TempRoot, bar, bars_batch, gc_request, generation_dirs, manifest_entries,
    partition_dir, request,
};
use stock_lake::commit::commit_partition;
use stock_lake::compaction::{
    GcLimits, GcRequest, MaintenanceFailPoint, gc_plan, gc_with, plan_tombstone_purge,
    purge_tombstones, tombstone_planned,
};
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::{Verify, read_generation, read_manifest_at};

const SECOND: i64 = 1_000_000_000;

/// Commits `count` snapshot generations, each one more bar than the last.
fn seed(root: &Path, count: u64) {
    let revisions = vec!["golden:gc-limits".to_string()];
    for generation in 1..=count {
        let rows: Vec<_> = (0..generation)
            .map(|index| bar("KRX:005930", index as i64, 70_000 + index as i64, 0))
            .collect();
        let batch = [bars_batch(&rows)];
        commit_partition(&request(root, &batch, generation - 1, "stream", &revisions))
            .expect("generation commits");
    }
}

fn committed_at(root: &Path, generation: u64) -> i64 {
    read_manifest_at(root, DATASET, PARTITION, generation)
        .expect("manifest")
        .committed_at_ns()
}

/// A request whose commit-age grace is one nanosecond, so only the
/// supersession rule can keep anything.
fn short_grace(root: &Path, now_ns: i64) -> GcRequest<'_> {
    GcRequest {
        grace_ns: 1,
        min_grace_ns: 1,
        ..gc_request(root, 1, now_ns)
    }
}

/// The partition's on-disk state that a plan must not change.
fn snapshot(root: &Path) -> (Vec<String>, Vec<String>, bool) {
    (
        generation_dirs(root),
        manifest_entries(root),
        partition_dir(root).join(layout::LOCK_FILE).exists(),
    )
}

/// The generation a reader resolved before the last commit stays readable
/// for the window after that commit, even when its own commit is already
/// older than the commit-age grace.
#[test]
fn a_generation_superseded_inside_the_window_is_kept() {
    let root = TempRoot::new("gc-superseded");
    seed(root.path(), 3);
    let last = committed_at(root.path(), 3);
    let window = GcLimits {
        superseded_grace_ns: 10 * SECOND,
    };

    // Five seconds after the last commit: by commit age alone 1 and 2 are
    // collectible; both were superseded less than ten seconds ago.
    let now = last + 5 * SECOND;
    let by_commit_age = gc_plan(&short_grace(root.path(), now), GcLimits::default()).expect("plan");
    assert_eq!(by_commit_age.collected, vec![1, 2]);
    let by_supersession = gc_plan(&short_grace(root.path(), now), window).expect("plan");
    assert!(by_supersession.collected.is_empty(), "{by_supersession:?}");
    assert_eq!(by_supersession.retained_in_grace, vec![1, 2]);
    let held = read_generation(root.path(), DATASET, PARTITION, 2, Verify::Sha256)
        .expect("the superseded generation is still readable");
    assert!(held.quarantined.is_empty(), "{:?}", held.quarantined);
    assert_eq!(held.num_rows(), 2);

    // Past the window both go, CURRENT stays.
    let later = last + 11 * SECOND;
    let plan = gc_plan(&short_grace(root.path(), later), window).expect("plan");
    assert_eq!(plan.collected, vec![1, 2]);
    let report = tombstone_planned(&short_grace(root.path(), later), &plan.collected)
        .expect("tombstone")
        .finish()
        .expect("finish");
    assert_eq!(report.collected, vec![1, 2]);
    assert_eq!(generation_dirs(root.path()), vec!["gen-3"]);
}

/// The plan takes no lock and changes nothing; applying it in chunks
/// collects exactly the planned set, oldest first.
#[test]
fn chunked_apply_collects_exactly_what_the_plan_names() {
    let root = TempRoot::new("gc-chunked");
    seed(root.path(), 7);
    let now = committed_at(root.path(), 7) + 3_600 * SECOND;
    let before = snapshot(root.path());
    let limits = GcLimits {
        superseded_grace_ns: 60 * SECOND,
    };
    let request = gc_request(root.path(), common::MIN_GRACE_NS, now);

    let plan = gc_plan(&request, limits).expect("plan");
    assert_eq!(plan.collected, vec![1, 2, 3, 4, 5, 6]);
    assert_eq!(plan.current, Some(7));
    assert_eq!(snapshot(root.path()), before, "a plan touches nothing");

    let mut passes = Vec::new();
    for chunk in plan.collected.chunks(2) {
        let sweep = tombstone_planned(&request, chunk).expect("tombstone");
        assert_eq!(sweep.tombstoned(), chunk);
        passes.push(sweep.finish().expect("finish").collected);
    }
    assert_eq!(passes, vec![vec![1, 2], vec![3, 4], vec![5, 6]]);
    assert_eq!(generation_dirs(root.path()), vec!["gen-7"]);
    assert!(!partition_dir(root.path()).join(layout::LOCK_FILE).exists());

    // Applying the same plan again finds nothing left to do.
    let again = tombstone_planned(&request, &plan.collected).expect("tombstone");
    assert!(again.tombstoned().is_empty());
    assert!(again.finish().expect("finish").collected.is_empty());
}

/// What can change between a plan and its apply is re-checked at the rename:
/// the pins of the apply call win, and CURRENT or anything past it is never
/// touched, whatever the caller passes.
#[test]
fn the_apply_rechecks_pins_and_current() {
    let root = TempRoot::new("gc-recheck");
    seed(root.path(), 4);
    let now = committed_at(root.path(), 4) + 3_600 * SECOND;
    let plan = gc_plan(
        &gc_request(root.path(), common::MIN_GRACE_NS, now),
        GcLimits::default(),
    )
    .expect("plan");
    assert_eq!(plan.collected, vec![1, 2, 3]);

    // A trial pinned 2 after the plan was made.
    let pinned = [2_u64];
    let request = GcRequest {
        pinned: &pinned,
        ..gc_request(root.path(), common::MIN_GRACE_NS, now)
    };
    let sweep = tombstone_planned(&request, &[3, 1, 2, 4, 9, 1]).expect("tombstone");
    assert_eq!(sweep.tombstoned(), &[1, 3]);
    assert_eq!(sweep.report().retained_pinned, vec![2]);
    let report = sweep.finish().expect("finish");
    assert_eq!(report.collected, vec![1, 3]);
    assert_eq!(generation_dirs(root.path()), vec!["gen-2", "gen-4"]);
}

#[test]
fn a_negative_supersession_window_is_refused() {
    let root = TempRoot::new("gc-limits-refused");
    seed(root.path(), 2);
    let now = committed_at(root.path(), 2) + 3_600 * SECOND;
    assert!(matches!(
        gc_plan(
            &gc_request(root.path(), common::MIN_GRACE_NS, now),
            GcLimits {
                superseded_grace_ns: -1,
            }
        ),
        Err(LakeError::InvalidArgument { .. })
    ));
    assert_eq!(generation_dirs(root.path()), vec!["gen-1", "gen-2"]);
}

const DAY: i64 = 86_400 * SECOND;

/// A tombstone goes only once its data is gone and it is a day old; the one
/// `recover` still needs — gc died between the rename and the deletion — is
/// never purged, and `recover` still finds it.
#[test]
fn tombstones_are_purged_only_after_their_data_and_a_day() {
    let root = TempRoot::new("gc-tombstones");
    seed(root.path(), 5);
    let now = committed_at(root.path(), 5) + 3_600 * SECOND;
    let request = gc_request(root.path(), common::MIN_GRACE_NS, now);

    // gc dies after tombstoning generation 1: its data is still on disk.
    assert!(gc_with(&request, MaintenanceFailPoint::AfterTombstoneRename).is_err());
    // A complete gc takes 2..4.
    let report = common::run_gc(&request).expect("gc");
    assert_eq!(report.collected, vec![2, 3, 4]);

    let young = plan_tombstone_purge(root.path(), DATASET, PARTITION, DAY, now).expect("plan");
    assert!(young.purgeable.is_empty(), "{young:?}");
    assert_eq!(young.kept_young, vec![2, 3, 4]);
    assert_eq!(young.kept_with_data, vec![1]);

    let later = now + 2 * DAY;
    let before = manifest_entries(root.path());
    let plan = plan_tombstone_purge(root.path(), DATASET, PARTITION, DAY, later).expect("plan");
    assert_eq!(
        manifest_entries(root.path()),
        before,
        "a plan removes nothing"
    );
    assert_eq!(plan.purgeable, vec![2, 3, 4]);
    assert_eq!(plan.kept_with_data, vec![1]);
    assert!(plan.bytes > 0);

    // Asked for 1 as well, the purge re-checks and keeps it: its data is there.
    let purged =
        purge_tombstones(root.path(), DATASET, PARTITION, &[1, 2, 3, 4, 5]).expect("purge");
    assert_eq!(purged, vec![2, 3, 4]);
    assert_eq!(
        manifest_entries(root.path()),
        vec!["gen-0000000001.json.tombstone", "gen-0000000005.json"]
    );

    // The kept tombstone is what lets recover remove generation 1's data.
    let recovered = common::recover_partition(root.path()).expect("recover");
    assert_eq!(recovered.removed_tombstoned_generations, vec![1]);
    assert_eq!(generation_dirs(root.path()), vec!["gen-5"]);
    let plan = plan_tombstone_purge(root.path(), DATASET, PARTITION, DAY, later).expect("plan");
    assert_eq!(plan.purgeable, vec![1]);
}
