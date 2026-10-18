//! Retired partitions (`stock_lake::retire`, lead 6e 2026-10-15): the marker,
//! written only while `CURRENT` is the verified generation; named reads and
//! commits refused; the retired gc — `CURRENT` included, after its grace from
//! the retirement, never a pinned generation, never past a commit made after
//! the retirement — leaving the marker and the tombstones. A retirement
//! without successors only under a stated cause (the source's terms expired the
//! rows, lead 2026-10-18).

mod common;

use std::fs;

use common::{
    DATASET, MIN_GRACE_NS, PARTITION, TempRoot, bar, bars_batch, gc_request, generation_dirs,
    manifest_entries, partition_dir, recover_partition, request,
};
use stock_lake::commit::commit_partition;
use stock_lake::compaction::{GcRequest, gc_retired, gc_retired_plan};
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::{
    StringEq, Verify, VisitError, read_generation, read_partition, read_partition_where,
    visit_partition,
};
use stock_lake::retire::{
    RETIRED_SCHEMA, RetireCause, RetireRequest, is_retired, read_marker, retire_partition,
};

const NO_REVISIONS: [String; 0] = [];
const SUCCESSOR: &str = "market=KR/tf=D1/date=2026-09-21";

/// Two committed generations.
fn two_generations(root: &TempRoot) {
    let first = [bars_batch(&[bar("005930", 1_000, 70_000, 0)])];
    commit_partition(&request(root.path(), &first, 0, "ingest-kr", &NO_REVISIONS)).expect("gen 1");
    let second = [bars_batch(&[
        bar("005930", 1_000, 70_000, 0),
        bar("005930", 2_000, 70_500, 0),
    ])];
    commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("gen 2");
}

fn successors() -> Vec<String> {
    vec![SUCCESSOR.to_string()]
}

fn retire<'a>(
    root: &'a TempRoot,
    generation: u64,
    successors: &'a [String],
    at: i64,
) -> RetireRequest<'a> {
    RetireRequest {
        root: root.path(),
        dataset: DATASET,
        partition: PARTITION,
        generation,
        successors,
        cause: RetireCause::Moved,
        writer_id: "nport-quarters",
        reason: "rows moved to the successor",
        now_ns: at,
    }
}

/// A deletion under the source's terms (no successor).
fn terms<'a>(root: &'a TempRoot, successors: &'a [String]) -> RetireRequest<'a> {
    RetireRequest {
        cause: RetireCause::TermsExpiry,
        reason: "source terms: kept 21 days",
        ..retire(root, 2, successors, now())
    }
}

fn now() -> i64 {
    layout::now_ns().expect("clock")
}

#[test]
fn a_retired_partition_refuses_every_named_read_and_every_commit() {
    let root = TempRoot::new("retire-refuse");
    two_generations(&root);
    let next = successors();
    let marker = retire_partition(&retire(&root, 2, &next, now())).expect("retired");
    assert_eq!(marker.schema, RETIRED_SCHEMA);
    assert_eq!(marker.retired_generation, 2);
    assert_eq!(marker.successors, next);
    assert!(is_retired(&partition_dir(root.path())));
    assert_eq!(
        read_marker(&partition_dir(root.path())).expect("read"),
        Some(marker)
    );

    let retired = |err: &LakeError| matches!(err, LakeError::Retired { generation: 2, .. });
    let err = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect_err("read");
    assert!(retired(&err), "{err}");
    let err = read_partition_where(
        root.path(),
        DATASET,
        PARTITION,
        Verify::Sha256,
        StringEq {
            column: "instrument_id",
            value: "005930",
        },
    )
    .expect_err("read where");
    assert!(retired(&err), "{err}");
    let err =
        read_generation(root.path(), DATASET, PARTITION, 1, Verify::Sha256).expect_err("gen 1");
    assert!(retired(&err), "{err}");
    let err = visit_partition(
        root.path(),
        DATASET,
        PARTITION,
        Verify::Sha256,
        |_batch| -> Result<(), ()> { Ok(()) },
    )
    .expect_err("visit");
    assert!(matches!(&err, VisitError::Lake(e) if retired(e)), "{err:?}");

    let third = [bars_batch(&[bar("005930", 3_000, 71_000, 0)])];
    let err = commit_partition(&request(root.path(), &third, 2, "ingest-kr", &NO_REVISIONS))
        .expect_err("commit");
    assert!(retired(&err), "{err}");
    assert_eq!(generation_dirs(root.path()), ["gen-1", "gen-2"]);
}

#[test]
fn the_marker_is_written_only_while_current_is_the_verified_generation() {
    let root = TempRoot::new("retire-moved");
    two_generations(&root);
    let next = successors();
    let err = retire_partition(&retire(&root, 1, &next, now())).expect_err("moved");
    assert!(
        matches!(
            err,
            LakeError::GenerationConflict {
                expected: 1,
                found: Some(2),
                ..
            }
        ),
        "{err}"
    );
    assert!(!is_retired(&partition_dir(root.path())));
    read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("still readable");

    let empty = TempRoot::new("retire-never");
    let err = retire_partition(&retire(&empty, 1, &next, now())).expect_err("never committed");
    assert!(matches!(err, LakeError::NotCommitted { .. }), "{err}");
}

#[test]
fn retiring_again_returns_the_marker_and_another_retirement_is_refused() {
    let root = TempRoot::new("retire-again");
    two_generations(&root);
    let next = successors();
    let first = retire_partition(&retire(&root, 2, &next, 10)).expect("retired");
    let again = retire_partition(&retire(&root, 2, &next, 20)).expect("again");
    assert_eq!(again, first);
    let other = vec!["market=KR/tf=D1/date=2026-09-22".to_string()];
    let err = retire_partition(&retire(&root, 2, &other, 30)).expect_err("other successors");
    assert!(matches!(err, LakeError::Retired { .. }), "{err}");
}

#[test]
fn a_retirement_names_its_successors_and_its_reason() {
    let root = TempRoot::new("retire-args");
    two_generations(&root);
    let none: Vec<String> = Vec::new();
    let itself = vec![PARTITION.to_string()];
    for successors in [&none, &itself] {
        let err = retire_partition(&retire(&root, 2, successors, now())).expect_err("refused");
        assert!(matches!(err, LakeError::InvalidArgument { .. }), "{err}");
    }
    let next = successors();
    let err = retire_partition(&RetireRequest {
        reason: " ",
        ..retire(&root, 2, &next, now())
    })
    .expect_err("no reason");
    assert!(matches!(err, LakeError::InvalidArgument { .. }), "{err}");
    assert!(!is_retired(&partition_dir(root.path())));
}

/// The cause rules: rows that moved name successors (an empty list is refused,
/// so no partition loses its rows quietly); rows deleted under a source's terms
/// name none and say so. A moved marker is written without the cause (the
/// markers before it, byte for byte), a terms marker with it; a cause differs =
/// another retirement.
#[test]
fn a_retirement_without_successors_is_a_deletion_under_the_sources_terms_only() {
    let root = TempRoot::new("retire-terms");
    two_generations(&root);
    let none: Vec<String> = Vec::new();
    let next = successors();
    let err = retire_partition(&terms(&root, &next)).expect_err("terms with successors");
    assert!(matches!(err, LakeError::InvalidArgument { .. }), "{err}");
    assert!(!is_retired(&partition_dir(root.path())));
    let marker = retire_partition(&terms(&root, &none)).expect("terms");
    assert_eq!(marker.cause, RetireCause::TermsExpiry);
    assert!(marker.successors.is_empty());
    let text =
        fs::read_to_string(layout::retired_path(&partition_dir(root.path()))).expect("marker");
    assert!(text.contains("\"cause\": \"TERMS_EXPIRY\""), "{text}");
    assert_eq!(
        read_marker(&partition_dir(root.path())).expect("read"),
        Some(marker.clone())
    );
    assert_eq!(
        retire_partition(&terms(&root, &none)).expect("again"),
        marker
    );
    let err = retire_partition(&retire(&root, 2, &next, now())).expect_err("moved now");
    assert!(matches!(err, LakeError::Retired { .. }), "{err}");
    let err = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect_err("read");
    assert!(matches!(err, LakeError::Retired { .. }), "{err}");

    let moved = TempRoot::new("retire-moved-bytes");
    two_generations(&moved);
    retire_partition(&retire(&moved, 2, &next, now())).expect("moved");
    let text =
        fs::read_to_string(layout::retired_path(&partition_dir(moved.path()))).expect("marker");
    assert!(!text.contains("cause"), "{text}");
    assert_eq!(
        read_marker(&partition_dir(moved.path()))
            .expect("read")
            .map(|m| m.cause),
        Some(RetireCause::Moved)
    );
}

#[test]
fn gc_takes_current_only_after_its_grace_from_the_retirement() {
    let root = TempRoot::new("retire-gc");
    two_generations(&root);
    let next = successors();
    let grace = MIN_GRACE_NS;
    let retired_at = now() + 10 * grace;
    retire_partition(&retire(&root, 2, &next, retired_at)).expect("retired");

    // Inside the retired generation's grace: the older one goes, CURRENT stays.
    let early = gc_retired(&gc_request(root.path(), grace, retired_at + grace / 2)).expect("gc");
    assert_eq!(early.collected, [1]);
    assert_eq!(early.retained_in_grace, [2]);
    assert_eq!(generation_dirs(root.path()), ["gen-2"]);
    assert!(layout::current_path(&partition_dir(root.path())).is_file());

    let late = gc_request(root.path(), grace, retired_at + 2 * grace);
    assert_eq!(gc_retired_plan(&late).expect("plan").collected, [2]);
    let report = gc_retired(&late).expect("gc");
    assert_eq!(report.collected, [2]);
    assert!(generation_dirs(root.path()).is_empty());
    assert!(!layout::current_path(&partition_dir(root.path())).exists());
    assert!(is_retired(&partition_dir(root.path())));
    assert_eq!(
        manifest_entries(root.path()),
        [
            "gen-0000000001.json.tombstone",
            "gen-0000000002.json.tombstone"
        ]
    );
    // Done is done: another pass finds nothing and refuses nothing.
    let again = gc_retired(&late).expect("again");
    assert!(again.collected.is_empty());
    // Recovery finds no generation to remove (staging residue of the commits is not the
    // retirement's to judge).
    let recovered = recover_partition(root.path()).expect("recover");
    assert!(recovered.removed_uncommitted_generations.is_empty());
    assert!(recovered.removed_orphan_generations.is_empty());
    assert!(recovered.removed_tombstoned_generations.is_empty());
}

#[test]
fn a_pinned_generation_of_a_retired_partition_is_never_collected_and_keeps_current() {
    let root = TempRoot::new("retire-pinned");
    two_generations(&root);
    let next = successors();
    let grace = MIN_GRACE_NS;
    let retired_at = now() + 10 * grace;
    retire_partition(&retire(&root, 2, &next, retired_at)).expect("retired");
    let pins = [2_u64];
    let pinned = GcRequest {
        pinned: &pins,
        ..gc_request(root.path(), grace, retired_at + 2 * grace)
    };
    let report = gc_retired(&pinned).expect("gc");
    assert_eq!(report.collected, [1]);
    assert_eq!(report.retained_pinned, [2]);
    assert_eq!(generation_dirs(root.path()), ["gen-2"]);
    assert!(layout::current_path(&partition_dir(root.path())).is_file());

    // An older pinned generation behind a collected CURRENT keeps CURRENT too,
    // so recovery never reads it as uncommitted.
    let root = TempRoot::new("retire-pinned-old");
    two_generations(&root);
    retire_partition(&retire(&root, 2, &next, retired_at)).expect("retired");
    let pins = [1_u64];
    let report = gc_retired(&GcRequest {
        pinned: &pins,
        ..gc_request(root.path(), grace, retired_at + 2 * grace)
    })
    .expect("gc");
    assert_eq!(report.collected, [2]);
    assert_eq!(report.retained_pinned, [1]);
    assert_eq!(generation_dirs(root.path()), ["gen-1"]);
    assert!(layout::current_path(&partition_dir(root.path())).is_file());
    let recovered = recover_partition(root.path()).expect("recover");
    assert!(recovered.removed_uncommitted_generations.is_empty());
    assert_eq!(generation_dirs(root.path()), ["gen-1"]);
}

#[test]
fn gc_stops_when_current_moved_after_the_retirement() {
    let root = TempRoot::new("retire-gc-moved");
    two_generations(&root);
    let next = successors();
    let grace = MIN_GRACE_NS;
    let retired_at = now() + 10 * grace;
    retire_partition(&retire(&root, 2, &next, retired_at)).expect("retired");
    // Something wrote around the lake's refusal.
    fs::write(layout::current_path(&partition_dir(root.path())), "3").expect("moved");
    let request = gc_request(root.path(), grace, retired_at + 2 * grace);
    for err in [
        gc_retired_plan(&request).expect_err("plan"),
        gc_retired(&request).expect_err("gc"),
    ] {
        assert!(
            matches!(
                err,
                LakeError::GenerationConflict {
                    expected: 2,
                    found: Some(3),
                    ..
                }
            ),
            "{err}"
        );
    }
    assert_eq!(generation_dirs(root.path()), ["gen-1", "gen-2"]);
}

#[test]
fn the_retired_gc_takes_retired_partitions_only() {
    let root = TempRoot::new("retire-gc-live");
    two_generations(&root);
    let err = gc_retired(&gc_request(root.path(), MIN_GRACE_NS, i64::MAX / 2)).expect_err("live");
    assert!(matches!(err, LakeError::InvalidArgument { .. }), "{err}");
    assert_eq!(generation_dirs(root.path()), ["gen-1", "gen-2"]);
}

#[test]
fn recovery_keeps_the_marker_and_clears_its_staging_file() {
    let root = TempRoot::new("retire-recover");
    two_generations(&root);
    let next = successors();
    retire_partition(&retire(&root, 2, &next, now())).expect("retired");
    let dir = partition_dir(root.path());
    fs::write(dir.join(layout::RETIRED_TMP_FILE), "{").expect("staging");
    let report = recover_partition(root.path()).expect("recover");
    assert_eq!(report.removed_partial_files, [layout::RETIRED_TMP_FILE]);
    assert!(
        report.unknown_entries.is_empty(),
        "{:?}",
        report.unknown_entries
    );
    assert!(is_retired(&dir));
}

#[test]
fn an_unreadable_marker_is_never_read_as_not_retired() {
    let root = TempRoot::new("retire-corrupt");
    two_generations(&root);
    fs::write(
        layout::retired_path(&partition_dir(root.path())),
        "not json",
    )
    .expect("marker");
    let err = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect_err("read");
    assert!(matches!(err, LakeError::CorruptRetired { .. }), "{err}");
}
