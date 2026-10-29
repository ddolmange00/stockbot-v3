//! `visit_partition`: a committed partition one batch at a time — the rows a
//! whole read returns, in the same order, each file checked exactly as
//! `read_partition` checks it before any of its rows is handed over.

mod common;

use std::fs;

use common::{
    PARTITION, TempRoot, bars_batch_of, generation_files, partition_dir, request, rows_of,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{
    VISIT_BATCH_ROWS, Verify, VisitError, read_partition, verified_files, visit_partition,
};

const NO_REVISIONS: [String; 0] = [];
const ROWS: usize = 20_000;

/// One file of [`ROWS`] rows in row groups of 4,096.
fn committed(root: &TempRoot) {
    let batches = [bars_batch_of(ROWS)];
    let commit = CommitRequest {
        heartbeat_rows: Some(4_096),
        ..request(root.path(), &batches, 0, "ingest-kr", &NO_REVISIONS)
    };
    commit_partition(&commit).expect("commit");
}

fn damage(root: &TempRoot) {
    let file = stock_lake::layout::generation_dir(&partition_dir(root.path()), 1)
        .join(&generation_files(root.path(), 1)[0]);
    let mut bytes = fs::read(&file).expect("file");
    let last = bytes.len() - 20;
    bytes[last] ^= 0xFF;
    fs::write(&file, bytes).expect("damaged");
}

#[test]
fn the_batches_are_the_rows_of_a_whole_read_in_order() {
    let root = TempRoot::new("visit");
    committed(&root);
    let whole = read_partition(root.path(), "bars", PARTITION, Verify::Sha256).expect("whole");
    let mut seen = Vec::new();
    let mut largest = 0;
    let outcome = visit_partition(
        root.path(),
        "bars",
        PARTITION,
        Verify::Sha256,
        |batch| -> Result<(), ()> {
            largest = largest.max(batch.num_rows());
            seen.extend(rows_of(&[batch]));
            Ok(())
        },
    )
    .expect("visit");
    assert_eq!(outcome.generation, whole.generation);
    assert!(outcome.quarantined.is_empty());
    assert_eq!(outcome.rows, ROWS as u64);
    assert_eq!(seen, rows_of(&whole.batches));
    assert!(largest <= VISIT_BATCH_ROWS, "{largest}");
}

#[test]
fn a_damaged_file_is_quarantined_as_a_whole_read_quarantines_it_and_none_of_it_is_visited() {
    let root = TempRoot::new("visit-damaged");
    committed(&root);
    damage(&root);
    let whole = read_partition(root.path(), "bars", PARTITION, Verify::Sha256).expect("whole");
    let mut visited = 0;
    let outcome = visit_partition(
        root.path(),
        "bars",
        PARTITION,
        Verify::Sha256,
        |batch| -> Result<(), ()> {
            visited += batch.num_rows();
            Ok(())
        },
    )
    .expect("visit");
    assert_eq!(visited, 0);
    assert_eq!(outcome.rows, 0);
    assert!(!whole.quarantined.is_empty());
    assert_eq!(outcome.quarantined, whole.quarantined);
}

#[test]
fn the_visitor_error_stops_the_read_at_once() {
    let root = TempRoot::new("visit-stop");
    committed(&root);
    let mut calls = 0;
    let err = visit_partition(root.path(), "bars", PARTITION, Verify::Sha256, |_batch| {
        calls += 1;
        Err("enough")
    })
    .expect_err("stopped");
    assert!(matches!(err, VisitError::Visitor("enough")), "{err:?}");
    assert_eq!(calls, 1);
}

#[test]
fn a_partition_never_committed_is_the_lake_error_a_whole_read_gives() {
    let root = TempRoot::new("visit-empty");
    let err = visit_partition(
        root.path(),
        "bars",
        PARTITION,
        Verify::Sha256,
        |_batch| -> Result<(), ()> { Ok(()) },
    )
    .expect_err("not committed");
    assert!(
        matches!(err, VisitError::Lake(LakeError::NotCommitted { .. })),
        "{err:?}"
    );
}

/// G2-T4 3: `verified_files` names the committed generation's files after the same checks, decoding
/// nothing — a damaged file is quarantined and not named; none committed is `NotCommitted`.
#[test]
fn verified_files_are_the_committed_files_that_pass_the_reads_checks() {
    let root = TempRoot::new("verified-files");
    assert!(matches!(
        verified_files(root.path(), "bars", PARTITION, Verify::Sha256),
        Err(LakeError::NotCommitted { .. })
    ));
    committed(&root);
    let ok = verified_files(root.path(), "bars", PARTITION, Verify::Sha256).expect("files");
    assert_eq!(ok.generation, 1);
    assert_eq!(ok.rows, ROWS as u64);
    assert_eq!(ok.files.len(), generation_files(root.path(), 1).len());
    assert!(ok.quarantined.is_empty());
    damage(&root);
    let bad = verified_files(root.path(), "bars", PARTITION, Verify::Sha256).expect("files");
    assert!(bad.files.is_empty());
    assert_eq!(bad.quarantined.len(), 1);
}

/// 2026-10-29 (desk speed): a file whose digest matched is not hashed again in this process while
/// its length and modified time hold. A same-length rewrite that keeps the modified time still reads
/// as verified (the digest pass was skipped); the same rewrite with the modified time moved is
/// hashed again and quarantined as a checksum mismatch.
#[test]
fn a_file_is_hashed_once_while_its_length_and_modified_time_hold() {
    let root = TempRoot::new("sealed-once");
    committed(&root);
    let first = verified_files(root.path(), "bars", PARTITION, Verify::Sha256).expect("files");
    assert!(first.quarantined.is_empty(), "{:?}", first.quarantined);
    let file = stock_lake::layout::generation_dir(&partition_dir(root.path()), 1)
        .join(&generation_files(root.path(), 1)[0]);
    let modified = fs::metadata(&file)
        .expect("meta")
        .modified()
        .expect("mtime");
    let mut bytes = fs::read(&file).expect("file");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xFF;
    fs::write(&file, &bytes).expect("rewritten");
    let reopen = || {
        fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .expect("open")
    };
    reopen().set_modified(modified).expect("mtime kept");
    let kept = verified_files(root.path(), "bars", PARTITION, Verify::Sha256).expect("files");
    assert!(kept.quarantined.is_empty(), "{:?}", kept.quarantined);
    reopen()
        .set_modified(modified + std::time::Duration::from_secs(1))
        .expect("mtime moved");
    let moved = verified_files(root.path(), "bars", PARTITION, Verify::Sha256).expect("files");
    assert!(
        matches!(
            moved.quarantined.as_slice(),
            [q] if matches!(q.reason, stock_lake::reader::QuarantineReason::ChecksumMismatch { .. })
        ),
        "{:?}",
        moved.quarantined
    );
}
