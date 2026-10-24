//! Golden: the crash matrix.
//!
//! For every injectable point the same questions are asked, because they are the
//! ones an operator asks after a restart:
//!
//! * (a) what does a reader see right now, and is the previous generation
//!   byte-for-byte what it was?
//! * (b) what is left on disk after `recover()`?
//! * (c) does the retry succeed, and at which generation?
//!
//! The answer is the same for the seven points before `CURRENT` is renamed — the
//! previous generation untouched, nothing left over, and `previous + 1`.
//! `AfterCurrentRename` is the one that differs: the commit already landed, so
//! the retry must recognise its own work instead of writing the same rows again.

mod common;

use common::{
    DATASET, PARTITION, TempRoot, bar, bars_batch, closes, current, generation_dirs,
    generation_files, manifest_bytes, manifest_entries, partition_dir, recover_partition, request,
    temp_entries,
};
use stock_lake::commit::{CommitRequest, FailPoint, commit_partition, commit_partition_with};
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::{Verify, read_partition};

const NO_REVISIONS: [String; 0] = [];

/// Baseline generation: two files, three rows, so "the previous generation is
/// untouched" is a statement about a file list and not about a single file.
fn baseline() -> [arrow::array::RecordBatch; 2] {
    [
        bars_batch(&[
            bar("KRX:005930", 1, 70_000, 0),
            bar("KRX:000660", 1, 180_000, 0),
        ]),
        bars_batch(&[bar("KRX:035420", 1, 210_000, 0)]),
    ]
}

/// Every fail point, end to end.
#[test]
fn crash_matrix() {
    for fail_point in FailPoint::ALL {
        let root = TempRoot::new(&format!("crash-{fail_point}"));
        let seed = baseline();
        commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
            .expect("baseline generation 1");
        let gen1_manifest = manifest_bytes(root.path(), 1);
        let gen1_files = generation_files(root.path(), 1);
        assert_eq!(gen1_files.len(), 2);

        let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
        let err = commit_partition_with(
            &request(root.path(), &second, 1, "ingest-kr", &NO_REVISIONS),
            fail_point,
        )
        .expect_err("the fail point must abort the commit");
        assert!(
            matches!(&err, LakeError::FailPointTriggered(point) if *point == fail_point),
            "{fail_point}: {err}"
        );

        // (a) the previous generation is bit-for-bit what it was
        assert_eq!(
            manifest_bytes(root.path(), 1),
            gen1_manifest,
            "{fail_point}"
        );
        assert_eq!(generation_files(root.path(), 1), gen1_files, "{fail_point}");

        let outcome =
            read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
        if fail_point.is_committed() {
            assert_eq!(outcome.generation, 2, "{fail_point}");
            assert_eq!(closes(&outcome.batches), vec![71_000], "{fail_point}");
        } else {
            assert_eq!(outcome.generation, 1, "{fail_point}");
            assert_eq!(
                closes(&outcome.batches),
                vec![70_000, 180_000, 210_000],
                "{fail_point}"
            );
        }
        assert!(outcome.quarantined.is_empty(), "{fail_point}");

        // (b) recovery
        let report = recover_partition(root.path()).expect("recover");
        match fail_point {
            FailPoint::MidTempWrite
            | FailPoint::AfterTempWrite
            | FailPoint::AfterSync
            | FailPoint::AfterChecksum => {
                assert_eq!(report.removed_temp_dirs.len(), 1, "{fail_point}");
                assert!(report.removed_partial_files.is_empty(), "{fail_point}");
                assert!(report.removed_orphan_generations.is_empty(), "{fail_point}");
                assert!(
                    report.removed_uncommitted_generations.is_empty(),
                    "{fail_point}"
                );
            }
            FailPoint::AfterManifestTmp => {
                assert_eq!(
                    report.removed_partial_files,
                    vec!["gen-0000000002.json.tmp"],
                    "{fail_point}"
                );
                assert_eq!(report.removed_orphan_generations, vec![2], "{fail_point}");
            }
            FailPoint::AfterManifestRename => {
                assert_eq!(
                    report.removed_uncommitted_generations,
                    vec![2],
                    "{fail_point}"
                );
                assert!(report.removed_partial_files.is_empty(), "{fail_point}");
            }
            FailPoint::AfterCurrentTmp => {
                assert_eq!(report.removed_partial_files, vec!["CURRENT.tmp"]);
                assert_eq!(
                    report.removed_uncommitted_generations,
                    vec![2],
                    "{fail_point}"
                );
            }
            FailPoint::AfterCurrentRename | FailPoint::None => {
                assert!(report.is_clean(), "{fail_point}: {report:?}");
            }
        }
        assert!(report.unknown_entries.is_empty(), "{fail_point}");
        assert!(report.quarantine_entries.is_empty(), "{fail_point}");

        // disk after recovery: no temp, no staging residue, no unreachable gen
        assert!(temp_entries(root.path()).is_empty(), "{fail_point}");
        let partition = partition_dir(root.path());
        assert!(
            !partition.join(layout::CURRENT_TMP_FILE).exists(),
            "{fail_point}"
        );
        assert!(
            !partition.join(layout::LOCK_FILE).exists(),
            "{fail_point}: recovery releases its own lock"
        );
        assert!(
            manifest_entries(root.path())
                .iter()
                .all(|name| !name.ends_with(".tmp")),
            "{fail_point}"
        );
        if fail_point.is_committed() {
            assert_eq!(generation_dirs(root.path()), vec!["gen-1", "gen-2"]);
            assert_eq!(current(root.path()), Some(2), "{fail_point}");
        } else {
            assert_eq!(generation_dirs(root.path()), vec!["gen-1"], "{fail_point}");
            assert_eq!(current(root.path()), Some(1), "{fail_point}");
        }
        assert_eq!(
            manifest_bytes(root.path(), 1),
            gen1_manifest,
            "{fail_point}"
        );

        // recovery is idempotent
        let again = recover_partition(root.path()).expect("recover twice");
        assert!(again.is_clean(), "{fail_point}: {again:?}");

        // (c) retry
        let retried = commit_partition(&request(
            root.path(),
            &second,
            1,
            "ingest-kr",
            &NO_REVISIONS,
        ))
        .expect("retry commits");
        assert_eq!(retried.generation(), 2, "{fail_point}");
        assert_eq!(current(root.path()), Some(2), "{fail_point}");
        assert_eq!(
            generation_dirs(root.path()),
            vec!["gen-1", "gen-2"],
            "{fail_point}: the retry must not leave a third generation"
        );
        let outcome =
            read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
        assert_eq!(outcome.generation, 2, "{fail_point}");
        assert_eq!(closes(&outcome.batches), vec![71_000], "{fail_point}");
        assert!(outcome.quarantined.is_empty(), "{fail_point}");
    }
}

/// `MidTempWrite` in detail: the bytes on disk are not a Parquet file, and that
/// is exactly why nothing downstream ever sees them.
#[test]
fn a_truncated_temp_file_never_reaches_a_generation() {
    let root = TempRoot::new("crash-truncated");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");

    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    commit_partition_with(
        &request(root.path(), &second, 1, "ingest-kr", &NO_REVISIONS),
        FailPoint::MidTempWrite,
    )
    .expect_err("truncated");

    let temp = temp_entries(root.path());
    assert_eq!(temp.len(), 1, "the half written directory is still there");
    assert_eq!(generation_dirs(root.path()), vec!["gen-1"]);
    assert_eq!(manifest_entries(root.path()), vec!["gen-0000000001.json"]);

    let report = recover_partition(root.path()).expect("recover");
    assert_eq!(report.removed_temp_dirs, temp);
    assert!(temp_entries(root.path()).is_empty());
}

/// `AfterCurrentRename` in detail: the commit is durable, the acknowledgement is
/// not. The retry returns the generation that already landed and writes nothing.
#[test]
fn unacknowledged_commit_is_recognised_by_its_retry() {
    let root = TempRoot::new("crash-ack");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");

    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    let err = commit_partition_with(
        &request(root.path(), &second, 1, "ingest-kr", &NO_REVISIONS),
        FailPoint::AfterCurrentRename,
    )
    .expect_err("no acknowledgement");
    assert!(matches!(err, LakeError::FailPointTriggered(_)), "{err}");

    let landed = stock_lake::reader::read_manifest_at(root.path(), DATASET, PARTITION, 2)
        .expect("the commit did land");

    let retried = commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("retry");
    assert_eq!(retried, landed, "the retry returns the very same manifest");
    assert_eq!(generation_dirs(root.path()), vec!["gen-1", "gen-2"]);
    assert_eq!(
        manifest_entries(root.path()),
        vec!["gen-0000000001.json", "gen-0000000002.json"]
    );
    assert!(temp_entries(root.path()).is_empty());
}

/// The same writer retrying with *different* rows is not a retry and not a
/// second writer either. It gets its own error so the two cannot be confused in
/// an incident review.
#[test]
fn same_writer_different_bytes_is_a_retry_content_mismatch() {
    let root = TempRoot::new("crash-retry-mismatch");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");
    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("generation 2");

    let different = [bars_batch(&[bar("KRX:005930", 2, 99_999, 0)])];
    let err = commit_partition(&request(
        root.path(),
        &different,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect_err("different rows are not a retry");
    let LakeError::RetryContentMismatch {
        generation,
        quarantined,
        ..
    } = &err
    else {
        panic!("expected RetryContentMismatch, got {err}");
    };
    assert_eq!(*generation, 2);
    assert!(quarantined.is_some(), "the retry's bytes are kept");

    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(closes(&outcome.batches), vec![71_000]);
}

/// Identical bytes are not enough to answer a retry: the lineage has to match
/// too.
///
/// A generation committed from `["r1"]` and a retry claiming `["r2"]` produce
/// the same Parquet file, so every byte-level check passes. Accepting it would
/// keep `["r1"]` on disk and throw the caller's `["r2"]` away — the partition
/// would then claim a provenance nobody asked for. Both arms are checked: the
/// mismatched retry is refused with the durable manifest untouched, and the
/// matching retry is idempotent.
#[test]
fn a_retry_with_different_provenance_is_refused() {
    let root = TempRoot::new("crash-provenance");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");

    let r1 = vec!["krx:rev-1".to_string()];
    let r2 = vec!["krx:rev-2".to_string()];
    let rows = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    let landed =
        commit_partition(&request(root.path(), &rows, 1, "ingest-kr", &r1)).expect("generation 2");
    assert_eq!(landed.source_revisions(), r1);
    let durable = manifest_bytes(root.path(), 2);

    // Arm 1: same rows, same writer, different provenance -> refused.
    let err = commit_partition(&request(root.path(), &rows, 1, "ingest-kr", &r2))
        .expect_err("a different lineage is not a retry");
    let LakeError::RetryProvenanceMismatch {
        generation,
        recorded,
        requested,
        quarantined,
    } = &err
    else {
        panic!("expected RetryProvenanceMismatch, got {err}");
    };
    assert_eq!(*generation, 2);
    assert_eq!(*recorded, r1);
    assert_eq!(*requested, r2);
    assert!(quarantined.is_some(), "the refused bytes are kept");
    assert!(
        err.to_string().contains("krx:rev-1") && err.to_string().contains("krx:rev-2"),
        "both revision sets are in the message: {err}"
    );

    // The durable manifest did not move, in bytes.
    assert_eq!(manifest_bytes(root.path(), 2), durable);
    assert_eq!(
        stock_lake::reader::read_manifest_at(root.path(), DATASET, PARTITION, 2)
            .expect("manifest")
            .source_revisions(),
        r1
    );
    assert_eq!(current(root.path()), Some(2));
    assert_eq!(generation_dirs(root.path()), vec!["gen-1", "gen-2"]);

    // Arm 2: the same retry with the provenance that actually landed.
    let retried =
        commit_partition(&request(root.path(), &rows, 1, "ingest-kr", &r1)).expect("idempotent");
    assert_eq!(retried, landed, "the very same manifest comes back");
    assert_eq!(manifest_bytes(root.path(), 2), durable);
    assert_eq!(
        generation_dirs(root.path()),
        vec!["gen-1", "gen-2"],
        "no generation 3"
    );
    assert!(temp_entries(root.path()).is_empty());

    // Order is part of the comparison, not a set: the same two revisions in the
    // other order is a different lineage.
    let both = vec!["krx:rev-1".to_string(), "krx:rev-2".to_string()];
    let reversed = vec!["krx:rev-2".to_string(), "krx:rev-1".to_string()];
    let third = [bars_batch(&[bar("KRX:005930", 3, 72_000, 0)])];
    commit_partition(&request(root.path(), &third, 2, "ingest-kr", &both)).expect("generation 3");
    let err = commit_partition(&request(root.path(), &third, 2, "ingest-kr", &reversed))
        .expect_err("reordered provenance is a different lineage");
    assert!(
        matches!(&err, LakeError::RetryProvenanceMismatch { recorded, requested, .. }
            if *recorded == both && *requested == reversed),
        "{err}"
    );
}

/// A generation directory left by a crash blocks the next commit rather than
/// being silently overwritten; `recover()` is the explicit way through.
#[test]
fn a_leftover_generation_directory_blocks_the_next_commit() {
    let root = TempRoot::new("crash-leftover");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");

    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    commit_partition_with(
        &request(root.path(), &second, 1, "ingest-kr", &NO_REVISIONS),
        FailPoint::AfterManifestRename,
    )
    .expect_err("crash before CURRENT");

    let err = commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect_err("the leftover directory must be surfaced, not overwritten");
    assert!(
        matches!(err, LakeError::GenerationDirExists { .. }),
        "{err}"
    );

    recover_partition(root.path()).expect("recover");
    let manifest = commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("retry");
    assert_eq!(manifest.generation(), 2);
}

/// Recovery leaves the committed generation alone even when older generations
/// are still on disk, and reports quarantined output without touching it.
#[test]
fn recovery_never_touches_history_current_or_quarantine() {
    let root = TempRoot::new("crash-history");
    let first = baseline();
    commit_partition(&request(root.path(), &first, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");
    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("generation 2");
    let third = [bars_batch(&[bar("KRX:005930", 3, 72_000, 0)])];
    commit_partition(&request(root.path(), &third, 2, "ingest-kr", &NO_REVISIONS))
        .expect("generation 3");

    // Produce a quarantine by letting a stale writer lose.
    let stale = [bars_batch(&[bar("KRX:000660", 3, 182_000, 0)])];
    commit_partition(&request(
        root.path(),
        &stale,
        2,
        "rogue-writer",
        &NO_REVISIONS,
    ))
    .expect_err("stale writer");

    let report = recover_partition(root.path()).expect("recover");
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.current, Some(3));
    assert_eq!(report.quarantine_entries.len(), 1);
    assert_eq!(
        generation_dirs(root.path()),
        vec!["gen-1", "gen-2", "gen-3"]
    );
    assert!(
        partition_dir(root.path())
            .join(layout::QUARANTINE_DIR)
            .join(&report.quarantine_entries[0])
            .exists(),
        "recovery reports quarantined output, it does not collect it"
    );
}

/// A second refusal with a colliding directory name gets a suffix; neither copy
/// is overwritten.
#[test]
fn quarantine_names_never_collide_destructively() {
    let root = TempRoot::new("crash-quarantine-collision");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");
    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("generation 2");

    let theirs = [bars_batch(&[bar("KRX:000660", 2, 180_000, 0)])];
    for _ in 0..2 {
        commit_partition(&request(
            root.path(),
            &theirs,
            1,
            "rogue-writer",
            &NO_REVISIONS,
        ))
        .expect_err("stale writer");
    }

    let entries = common::quarantine_entries(root.path());
    assert_eq!(entries.len(), 2, "both refusals are kept: {entries:?}");
    for entry in &entries {
        assert!(
            partition_dir(root.path())
                .join(layout::QUARANTINE_DIR)
                .join(entry)
                .join("part-0000.parquet")
                .exists(),
            "{entry} kept its bytes"
        );
    }
}

/// An entry this crate did not write is reported and left alone. A recovery
/// routine that deletes what it does not recognise turns a crash into data loss.
#[test]
fn unknown_entries_are_reported_not_deleted() {
    let root = TempRoot::new("crash-unknown");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");

    let partition = partition_dir(root.path());
    std::fs::create_dir_all(partition.join("gen-007")).expect("padded name");
    std::fs::write(partition.join("NOTES.txt"), b"owner note").expect("stray file");

    let report = recover_partition(root.path()).expect("recover");
    assert!(report.is_clean(), "{report:?}");
    let mut unknown = report.unknown_entries.clone();
    unknown.sort();
    assert_eq!(unknown, vec!["NOTES.txt", "gen-007"]);
    assert!(partition.join("gen-007").exists());
    assert!(partition.join("NOTES.txt").exists());
}

/// Recovery assumes no writer is running, and enforces it — by **heartbeat, not
/// by age**.
///
/// Committing a full trading day legitimately takes minutes. If recovery broke a
/// lock because it was *acquired* long ago, it would delete the generation
/// directory that writer is still filling. So the holder stamps `heartbeat_ns`
/// between steps and only a silent heartbeat is stale; `acquired_at_ns` is
/// diagnostics.
#[test]
fn recovery_judges_a_lock_by_its_heartbeat_not_its_age() {
    let root = TempRoot::new("crash-recover-lock");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");

    let partition = partition_dir(root.path());
    let one_second = 1_000_000_000_i64;
    let one_hour = 3_600_000_000_000_i64;

    let held =
        stock_lake::PartitionLock::acquire(&partition, "live-writer", std::time::Duration::ZERO)
            .expect("hold the lock");

    // A writer that is still beating survives, whatever the threshold.
    held.beat().expect("heartbeat");
    let err = stock_lake::recover(root.path(), DATASET, PARTITION, one_second)
        .expect_err("a beating writer stops recovery");
    match err {
        LakeError::PartitionLocked { holder, .. } => {
            assert!(holder.contains("live-writer"), "{holder}");
            assert!(holder.contains("heartbeat_ns"), "{holder}");
            assert!(holder.contains("acquired_at_ns"), "{holder}");
        }
        other => panic!("expected PartitionLocked, got {other}"),
    }

    // An hour-old acquisition with a fresh heartbeat is still a live writer.
    // (The body is rewritten by hand because `acquired_at_ns` is stamped at
    // acquire time and cannot be backdated through the API.)
    let now = layout::now_ns().expect("clock");
    std::fs::write(
        partition.join(layout::LOCK_FILE),
        serde_json::json!({
            "writer_id": "long-running-writer",
            "pid": std::process::id(),
            "acquired_at_ns": now - one_hour,
            "heartbeat_ns": now,
            // Same fence: this is the *same* holder, just one that acquired long
            // ago and is still beating.
            "fence": held.fence(),
        })
        .to_string(),
    )
    .expect("craft an old-but-beating lock");
    let err = stock_lake::recover(root.path(), DATASET, PARTITION, one_second)
        .expect_err("age of acquisition is not the criterion");
    assert!(matches!(err, LakeError::PartitionLocked { .. }), "{err}");

    // The heartbeat stops. Now it is stale.
    held.heartbeat(now - one_hour).expect("stop beating");
    let report = stock_lake::recover(root.path(), DATASET, PARTITION, one_second)
        .expect("a silent heartbeat is breakable");
    let broken = report.broken_lock.as_ref().expect("the break is reported");
    assert!(broken.contains("live-writer"), "{broken}");
    assert!(!report.is_clean(), "breaking a lock is not a clean run");
    assert!(!partition.join(layout::LOCK_FILE).exists());
    drop(held);
}

/// A generation number whose manifest is already published can never be handed
/// out again.
///
/// The reservation file is *consumed by the rename* that publishes the manifest,
/// so `create_new` on it stops fencing the moment the commit succeeds. The
/// published `gen-N.json` is the fence that cannot be un-published, and it is
/// checked first.
#[test]
fn a_published_manifest_fences_its_generation_number() {
    let root = TempRoot::new("crash-published-fence");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");

    // Writer A publishes the manifest for generation 2 and dies before CURRENT.
    let mine = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    commit_partition_with(
        &request(root.path(), &mine, 1, "writer-a", &NO_REVISIONS),
        FailPoint::AfterManifestRename,
    )
    .expect_err("crash before CURRENT");
    assert!(
        manifest_entries(root.path()).contains(&"gen-0000000002.json".to_string()),
        "generation 2 is published"
    );
    // Remove only the data directory, so the early `GenerationDirExists` guard
    // steps aside and the reservation fence is the thing under test.
    std::fs::remove_dir_all(layout::generation_dir(&partition_dir(root.path()), 2))
        .expect("drop the data directory");

    // Writer B, still believing generation 1 is current, encodes and reaches the
    // reservation step.
    let theirs = [bars_batch(&[bar("KRX:000660", 2, 180_000, 0)])];
    let err = commit_partition(&request(root.path(), &theirs, 1, "writer-b", &NO_REVISIONS))
        .expect_err("generation 2 is already published");
    let LakeError::GenerationConflict {
        expected,
        quarantined,
        single_writer_violation,
        ..
    } = &err
    else {
        panic!("expected GenerationConflict, got {err}");
    };
    assert_eq!(*expected, 1);
    assert!(*single_writer_violation);
    assert!(quarantined.is_some(), "B's bytes are kept as evidence");

    // A's published manifest is untouched and no reservation was created.
    assert!(
        manifest_entries(root.path())
            .iter()
            .all(|name| !name.ends_with(".tmp")),
        "{:?}",
        manifest_entries(root.path())
    );
    assert_eq!(current(root.path()), Some(1));
}

/// A generation reservation fences its number until `recover()` clears it.
///
/// The commit path never deletes a reservation — deleting it would reopen the
/// number to a writer that never saw the attempt that took it. Only recovery,
/// holding the lock with no writer running, removes it.
#[test]
fn a_reservation_fences_the_generation_until_recovery() {
    let root = TempRoot::new("crash-reservation");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");

    // Reserve generation 2 by hand, as a crashed writer would have.
    let reservation = layout::manifest_tmp_path(&partition_dir(root.path()), 2);
    layout::create_new_sync(&reservation, b"").expect("reserve");

    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    let err = commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect_err("generation 2 is already reserved");
    assert!(
        matches!(err, LakeError::GenerationReserved { generation: 2, .. }),
        "{err}"
    );
    assert_eq!(current(root.path()), Some(1));
    assert_eq!(generation_dirs(root.path()), vec!["gen-1"]);
    assert_eq!(common::quarantine_entries(root.path()).len(), 1);

    let report = recover_partition(root.path()).expect("recover");
    assert_eq!(
        report.removed_partial_files,
        vec!["gen-0000000002.json.tmp"]
    );
    let manifest = commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("retry after recovery");
    assert_eq!(manifest.generation(), 2);
}

/// A writer that hands in a partition it does not own cannot reach the disk at
/// all; this keeps `CommitRequest`'s partition field honest in the crash tests.
#[test]
fn crash_tests_use_a_real_partition() {
    let root = TempRoot::new("crash-partition-check");
    let seed = baseline();
    let bad = CommitRequest {
        partition: "lake/canonical/bars/market=KR/tf=D1/date=2026-09-20",
        ..request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS)
    };
    assert!(matches!(
        commit_partition(&bad),
        Err(LakeError::InvalidArgument { .. })
    ));
}

/// Being broken is not something a holder can notice on its own, so the lock
/// carries a fence.
///
/// The split-brain this prevents: recovery judges A stale and B takes over;
/// A then resumes — from a pause, a swap-out, a long GC — with an in-memory
/// guard that still looks valid. Without a fence A's next heartbeat overwrites
/// B's lock and A's `drop` deletes it, handing the partition to a third writer
/// while B is mid-commit. With one, every one of A's actions refuses first and
/// B's lock file is left byte-for-byte alone.
#[test]
fn a_broken_holder_cannot_touch_its_successors_lock() {
    let root = TempRoot::new("crash-fence");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");
    let partition = partition_dir(root.path());
    let thirty_s = 30_000_000_000_i64;

    // A holds the lock, then stops beating.
    let a = stock_lake::PartitionLock::acquire(&partition, "writer-a", std::time::Duration::ZERO)
        .expect("A takes the lock");
    let a_fence = a.fence();
    a.heartbeat(layout::now_ns().expect("clock") - 31_000_000_000)
        .expect("A's last beat, 31s ago");

    // Recovery breaks it and B takes over.
    let report = stock_lake::recover(root.path(), DATASET, PARTITION, thirty_s)
        .expect("a silent heartbeat is breakable");
    assert!(report.broken_lock.is_some());
    let b = stock_lake::PartitionLock::acquire(&partition, "writer-b", std::time::Duration::ZERO)
        .expect("B takes the lock");
    assert_ne!(b.fence(), a_fence, "a new acquisition mints a new fence");
    let b_lock_bytes = std::fs::read(partition.join(layout::LOCK_FILE)).expect("B's lock");

    // A resumes. Every action it can take is refused, and B's file is untouched.
    let lost = |err: &LakeError| {
        matches!(err, LakeError::LockLost { expected, found }
            if *expected == a_fence && *found == Some(b.fence()))
    };
    let err = a.verify().expect_err("A no longer owns the lock");
    assert!(lost(&err), "{err}");
    let err = a.beat().expect_err("A must not heartbeat over B");
    assert!(lost(&err), "{err}");
    assert_eq!(
        std::fs::read(partition.join(layout::LOCK_FILE)).expect("B's lock"),
        b_lock_bytes,
        "B's lock is byte-for-byte unchanged"
    );
    assert!(
        !partition.join(layout::LOCK_TMP_FILE).exists(),
        "A's staging write is cleaned up, not left to be renamed later"
    );

    // A resuming its commit refuses before the first mutation.
    let resumed = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    let err = stock_lake::commit_partition_locked(
        &request(root.path(), &resumed, 1, "writer-a", &NO_REVISIONS),
        FailPoint::None,
        &a,
    )
    .expect_err("a broken holder cannot commit");
    assert!(lost(&err), "{err}");
    assert_eq!(current(root.path()), Some(1), "nothing was written");
    assert!(temp_entries(root.path()).is_empty());

    // A's drop leaves B's lock in place.
    drop(a);
    assert_eq!(
        std::fs::read(partition.join(layout::LOCK_FILE)).expect("B's lock survives A's drop"),
        b_lock_bytes
    );

    // B commits normally through its own lock.
    let mine = [bars_batch(&[bar("KRX:000660", 2, 180_000, 0)])];
    let manifest = stock_lake::commit_partition_locked(
        &request(root.path(), &mine, 1, "writer-b", &NO_REVISIONS),
        FailPoint::None,
        &b,
    )
    .expect("B owns the partition");
    assert_eq!(manifest.generation(), 2);
    assert_eq!(current(root.path()), Some(2));
    b.release().expect("B releases its own lock");
    assert!(!partition.join(layout::LOCK_FILE).exists());
}

/// The staleness boundary, three cases.
///
/// The heartbeat is stamped exactly 30 s in the past and the threshold moves
/// around it. Recovery breaks when `now - heartbeat > stale_lock_after_ns`, and
/// the few milliseconds between stamping and reading are what make 30 s fall on
/// the "stale" side — stated here rather than left to chance.
#[test]
fn recovery_staleness_boundary_is_29_30_31_seconds() {
    let second = 1_000_000_000_i64;
    for (threshold_s, breaks) in [(29_i64, true), (30, true), (31, false)] {
        let root = TempRoot::new(&format!("crash-boundary-{threshold_s}"));
        let seed = baseline();
        commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
            .expect("generation 1");
        let partition = partition_dir(root.path());

        let held =
            stock_lake::PartitionLock::acquire(&partition, "writer-a", std::time::Duration::ZERO)
                .expect("take the lock");
        held.heartbeat(layout::now_ns().expect("clock") - 30 * second)
            .expect("beat 30s ago");

        let outcome = stock_lake::recover(root.path(), DATASET, PARTITION, threshold_s * second);
        if breaks {
            let report = outcome.unwrap_or_else(|err| {
                panic!("{threshold_s}s threshold must break a 30s-silent lock: {err}")
            });
            assert!(report.broken_lock.is_some(), "{threshold_s}s");
            assert!(
                held.verify().is_err(),
                "{threshold_s}s: the broken holder's fence is invalidated"
            );
        } else {
            let err = outcome.expect_err("31s threshold must not break a 30s-silent lock");
            assert!(matches!(err, LakeError::PartitionLocked { .. }), "{err}");
            assert!(held.verify().is_ok(), "{threshold_s}s: still ours");
        }
        drop(held);
    }
}

/// `commit_partition_locked` refuses a lock that guards a different partition,
/// so "I hold *a* lock" can never be mistaken for "I hold *this* lock".
#[test]
fn a_lock_for_another_partition_is_refused() {
    let root = TempRoot::new("crash-fence-wrong-partition");
    let other = layout::partition_dir(root.path(), DATASET, "market=KR/tf=D1/date=2026-09-21")
        .expect("other partition");
    layout::create_dir_all(&other).expect("create");
    let wrong = stock_lake::PartitionLock::acquire(&other, "writer-a", std::time::Duration::ZERO)
        .expect("lock the other partition");

    let seed = baseline();
    let err = stock_lake::commit_partition_locked(
        &request(root.path(), &seed, 0, "writer-a", &NO_REVISIONS),
        FailPoint::None,
        &wrong,
    )
    .expect_err("that lock guards somewhere else");
    assert!(
        matches!(&err, LakeError::InvalidArgument { field, .. } if field == "lock"),
        "{err}"
    );
}

// ---- the liveness probe (FIX-1025 F1) ----

fn probe_gone(_pid: u32) -> stock_lake::HolderLiveness {
    stock_lake::HolderLiveness::Gone
}
/// The recorded writer itself: a process that started before any lock here.
fn probe_alive_writer(_pid: u32) -> stock_lake::HolderLiveness {
    stock_lake::HolderLiveness::Alive { start_time_ns: 1 }
}
/// A newer process that reused the pid.
fn probe_alive_reused(_pid: u32) -> stock_lake::HolderLiveness {
    stock_lake::HolderLiveness::Alive {
        start_time_ns: i64::MAX,
    }
}
fn probe_opaque(_pid: u32) -> stock_lake::HolderLiveness {
    stock_lake::HolderLiveness::Opaque
}

/// A committed partition and a lock on it whose heartbeat went silent an hour ago.
fn silent_lock(name: &str) -> (TempRoot, stock_lake::PartitionLock) {
    let root = TempRoot::new(name);
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");
    let held = stock_lake::PartitionLock::acquire(
        &partition_dir(root.path()),
        "dead-writer",
        std::time::Duration::ZERO,
    )
    .expect("hold the lock");
    let now = layout::now_ns().expect("clock");
    held.heartbeat(now - 3_600_000_000_000)
        .expect("stop beating");
    (root, held)
}

/// Silent heartbeat and a gone pid: broken, and the report says why.
#[test]
fn a_silent_lock_whose_writer_is_gone_is_broken() {
    let (root, held) = silent_lock("probe-gone");
    let report = stock_lake::recover::recover_with(
        root.path(),
        DATASET,
        PARTITION,
        stock_lake::recover::DEFAULT_STALE_LOCK_NS,
        probe_gone,
    )
    .expect("a dead writer's lock is broken");
    assert!(
        report
            .broken_lock
            .as_deref()
            .is_some_and(|b| b.contains("dead-writer"))
    );
    assert_eq!(report.broken_lock_reason, Some("gone"));
    assert!(matches!(held.verify(), Err(LakeError::LockLost { .. })));
}

/// Silent heartbeat, but the recorded process still runs: a stalled writer is
/// not a dead one, so the lock stands.
#[test]
fn a_silent_lock_whose_writer_still_runs_is_not_broken() {
    let (root, held) = silent_lock("probe-alive");
    let err = stock_lake::recover::recover_with(
        root.path(),
        DATASET,
        PARTITION,
        stock_lake::recover::DEFAULT_STALE_LOCK_NS,
        probe_alive_writer,
    )
    .expect_err("the writer is alive");
    match err {
        LakeError::PartitionLocked { partition, holder } => {
            assert!(holder.contains("dead-writer"), "{holder}");
            assert!(partition.contains("date=2026-09-20"), "{partition}");
        }
        other => panic!("expected PartitionLocked, got {other}"),
    }
    assert!(held.verify().is_ok(), "still ours");
}

/// Silent heartbeat and the pid now belongs to a process that started after the
/// lock was taken: the writer is gone, the lock is broken.
#[test]
fn a_silent_lock_whose_pid_was_reused_is_broken() {
    let (root, held) = silent_lock("probe-reused");
    let report = stock_lake::recover::recover_with(
        root.path(),
        DATASET,
        PARTITION,
        stock_lake::recover::DEFAULT_STALE_LOCK_NS,
        probe_alive_reused,
    )
    .expect("a reused pid is not the writer");
    assert_eq!(report.broken_lock_reason, Some("reused"));
    assert!(matches!(held.verify(), Err(LakeError::LockLost { .. })));
}

/// A probe that cannot see the process leaves the heartbeat as the only signal.
#[test]
fn an_opaque_pid_falls_back_to_the_heartbeat() {
    let (root, _held) = silent_lock("probe-opaque");
    let report = stock_lake::recover::recover_with(
        root.path(),
        DATASET,
        PARTITION,
        stock_lake::recover::DEFAULT_STALE_LOCK_NS,
        probe_opaque,
    )
    .expect("silent past the bound");
    assert_eq!(report.broken_lock_reason, Some("opaque"));
}

/// A beating writer is never broken, even when the probe calls its pid gone:
/// the heartbeat is judged first.
#[test]
fn a_beating_lock_is_not_broken_even_if_its_pid_reads_gone() {
    let root = TempRoot::new("probe-fresh-gone");
    let seed = baseline();
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS))
        .expect("generation 1");
    let held = stock_lake::PartitionLock::acquire(
        &partition_dir(root.path()),
        "live-writer",
        std::time::Duration::ZERO,
    )
    .expect("hold the lock");
    held.beat().expect("heartbeat");
    let err = stock_lake::recover::recover_with(
        root.path(),
        DATASET,
        PARTITION,
        stock_lake::recover::DEFAULT_STALE_LOCK_NS,
        probe_gone,
    )
    .expect_err("a beating writer stops recovery");
    assert!(matches!(err, LakeError::PartitionLocked { .. }), "{err}");
    assert!(held.verify().is_ok());
}

/// A torn lock body is not evidence of death, probe or not.
#[test]
fn an_unreadable_lock_body_is_not_broken() {
    let root = TempRoot::new("probe-torn");
    let partition = partition_dir(root.path());
    layout::create_dir_all(&partition).expect("partition");
    std::fs::write(partition.join(layout::LOCK_FILE), b"{\"writer_id\":\"torn").expect("torn");
    let err = stock_lake::recover::recover_with(
        root.path(),
        DATASET,
        PARTITION,
        stock_lake::recover::DEFAULT_STALE_LOCK_NS,
        probe_gone,
    )
    .expect_err("torn is not stale");
    assert!(matches!(err, LakeError::PartitionLocked { .. }), "{err}");
}

/// The writer path: a dead writer's lock and half-written output are cleared,
/// the lock is taken, and the zombie that resumes is refused before any rename.
#[test]
fn acquire_or_break_takes_a_dead_writers_partition() {
    let (root, zombie) = silent_lock("probe-acquire");
    let partition = partition_dir(root.path());
    // The dead writer's encode residue.
    let residue = partition.join(layout::TEMP_DIR).join("dead-writer-1-2-3");
    std::fs::create_dir_all(&residue).expect("residue");
    std::fs::write(residue.join("part-0.parquet"), b"half").expect("half a file");

    let lock = stock_lake::recover::acquire_or_break_with(&partition, "next-writer", probe_gone)
        .expect("the dead writer's lock is broken and taken");
    assert!(!residue.exists(), "the dead writer's output is removed");
    assert!(lock.verify().is_ok());
    assert!(matches!(zombie.verify(), Err(LakeError::LockLost { .. })));
    drop(zombie);
    assert!(
        lock.verify().is_ok(),
        "the zombie's drop leaves our lock alone"
    );
    drop(lock);

    // And a live holder is still refused after the wait.
    let live = stock_lake::PartitionLock::acquire(&partition, "live", std::time::Duration::ZERO)
        .expect("hold");
    live.beat().expect("beat");
    let err = stock_lake::recover::acquire_or_break_with(&partition, "next-writer", probe_gone)
        .expect_err("a beating holder keeps its lock");
    assert!(matches!(err, LakeError::PartitionLocked { .. }), "{err}");
}
