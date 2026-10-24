//! Golden: commit and read.
//!
//! One theme runs through every case: a partition is whatever `CURRENT` says it
//! is. Nothing a writer leaves on disk — temp output, a future generation, a
//! refused commit — can change that, and a file the reader cannot vouch for is
//! reported rather than skipped.

mod common;

use std::fs;
use std::sync::{Arc, Barrier};

use arrow::array::{ArrayRef, RecordBatch, StringArray};
use common::{
    COMMIT_KEY, DATASET, PARTITION, SCHEMA_VERSION, TempRoot, bar, bars_batch, closes, current,
    generation_dirs, manifest_entries, partition_dir, quarantine_entries, request, rows_of,
    temp_entries,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::layout::{self, PartitionLock};
use stock_lake::reader::{QuarantineReason, Verify, read_partition};

const NO_REVISIONS: [String; 0] = [];

/// Three batches in, three files out, the same rows back.
#[test]
fn happy_path_round_trips_three_batches() {
    let root = TempRoot::new("commit-happy");
    let batches = [
        bars_batch(&[
            bar("KRX:005930", 1, 70_000, 0),
            bar("KRX:000660", 1, 180_000, 0),
        ]),
        bars_batch(&[bar("KRX:035420", 1, 210_000, 0)]),
        bars_batch(&[
            bar("KRX:005930", 2, 70_500, 0),
            bar("KRX:000660", 2, 181_000, 0),
        ]),
    ];
    let manifest = commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("first commit");

    assert_eq!(manifest.generation(), 1);
    assert_eq!(manifest.dataset(), DATASET);
    assert_eq!(manifest.partition(), PARTITION);
    assert_eq!(manifest.schema_version(), SCHEMA_VERSION);
    assert_eq!(manifest.total_rows(), 5);
    assert_eq!(
        manifest
            .files()
            .iter()
            .map(stock_lake::FileEntry::path)
            .collect::<Vec<_>>(),
        vec![
            "part-0000.parquet",
            "part-0001.parquet",
            "part-0002.parquet"
        ]
    );
    assert!(manifest.files().iter().all(|file| file.bytes() > 0));
    assert_eq!(current(root.path()), Some(1));
    assert_eq!(manifest_entries(root.path()), vec!["gen-0000000001.json"]);
    assert!(temp_entries(root.path()).is_empty(), "temp is cleaned up");
    assert!(
        PartitionLock::holder(&partition_dir(root.path()))
            .expect("lock state")
            .is_none(),
        "the lock is released when the commit returns"
    );

    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 1);
    assert!(outcome.quarantined.is_empty());
    assert_eq!(outcome.num_rows(), 5);
    assert_eq!(
        closes(&outcome.batches),
        vec![70_000, 180_000, 210_000, 70_500, 181_000]
    );

    // A second commit supersedes the first; both generations stay on disk.
    let next = [bars_batch(&[bar("KRX:005930", 3, 71_000, 0)])];
    let second = commit_partition(&request(root.path(), &next, 1, "ingest-kr", &NO_REVISIONS))
        .expect("second");
    assert_eq!(second.generation(), 2);
    assert_eq!(current(root.path()), Some(2));
    assert_eq!(generation_dirs(root.path()), vec!["gen-1", "gen-2"]);
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 2);
    assert_eq!(closes(&outcome.batches), vec![71_000]);
}

/// Reading a partition nothing was ever committed to is `NotCommitted`, not an
/// empty success.
#[test]
fn uncommitted_partition_is_not_an_empty_partition() {
    let root = TempRoot::new("commit-uncommitted");
    let err = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256)
        .expect_err("nothing committed");
    assert!(matches!(err, LakeError::NotCommitted { .. }), "{err}");
}

/// A stale `expected_prev` loses the compare-and-swap and nothing is written.
#[test]
fn stale_expectation_loses_the_cas() {
    let root = TempRoot::new("commit-cas");
    let batches = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("commit");

    let other = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    let err = commit_partition(&request(root.path(), &other, 5, "ingest-kr", &NO_REVISIONS))
        .expect_err("expected_prev 5 but CURRENT is 1");
    assert!(
        matches!(
            err,
            LakeError::GenerationConflict {
                expected: 5,
                found: Some(1),
                quarantined: None,
                single_writer_violation: false,
            }
        ),
        "{err}"
    );
    assert_eq!(current(root.path()), Some(1));
    assert_eq!(generation_dirs(root.path()), vec!["gen-1"]);
}

/// `expected_prev = 0` means "nothing is committed" — it is never a blind
/// append. Re-using it after generation 1 exists is the retry of that first
/// commit: identical bytes are answered idempotently, different bytes are
/// refused.
#[test]
fn expected_prev_zero_means_nothing_is_committed() {
    let root = TempRoot::new("commit-zero");
    let batches = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    let first = commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("first commit takes expected_prev = 0");

    let repeated = commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("the same first commit, retried");
    assert_eq!(repeated, first, "no second generation for the same bytes");
    assert_eq!(generation_dirs(root.path()), vec!["gen-1"]);

    let different = [bars_batch(&[bar("KRX:005930", 9, 79_000, 0)])];
    let err = commit_partition(&request(
        root.path(),
        &different,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect_err("0 is not a blind append");
    assert!(
        matches!(err, LakeError::RetryContentMismatch { generation: 1, .. }),
        "{err}"
    );
    assert_eq!(current(root.path()), Some(1));
    assert_eq!(generation_dirs(root.path()), vec!["gen-1"]);
}

/// Two writers, reproduced sequentially: the second one holds an `expected_prev`
/// the first already superseded. It loses, its own encoded output is parked in
/// `_quarantine/` instead of deleted, and the result says the single-writer
/// contract was broken.
#[test]
fn second_writer_is_refused_and_its_output_is_quarantined() {
    let root = TempRoot::new("commit-two-writers");
    let first = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(root.path(), &first, 0, "ingest-kr", &NO_REVISIONS)).expect("gen 1");
    let second = [bars_batch(&[bar("KRX:005930", 2, 71_000, 0)])];
    commit_partition(&request(
        root.path(),
        &second,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("gen 2");

    let theirs = [bars_batch(&[bar("KRX:000660", 2, 180_000, 0)])];
    let err = commit_partition(&request(
        root.path(),
        &theirs,
        1,
        "rogue-writer",
        &NO_REVISIONS,
    ))
    .expect_err("a second writer must not publish");

    let LakeError::GenerationConflict {
        expected,
        found,
        quarantined,
        single_writer_violation,
    } = &err
    else {
        panic!("expected a generation conflict, got {err}");
    };
    assert_eq!(*expected, 1);
    assert_eq!(*found, Some(2));
    assert!(*single_writer_violation);
    let quarantined = quarantined.as_ref().expect("output is quarantined");
    assert!(
        quarantined.starts_with("_quarantine/rogue-writer-"),
        "{quarantined}"
    );

    let entries = quarantine_entries(root.path());
    assert_eq!(entries.len(), 1);
    let dir = partition_dir(root.path())
        .join(layout::QUARANTINE_DIR)
        .join(&entries[0]);
    let evidence =
        fs::read_to_string(dir.join(layout::QUARANTINE_EVIDENCE)).expect("evidence is written");
    assert!(evidence.contains("SingleWriterViolation"), "{evidence}");
    assert!(dir.join("part-0000.parquet").exists());

    // The lake itself is untouched.
    assert_eq!(current(root.path()), Some(2));
    assert_eq!(generation_dirs(root.path()), vec!["gen-1", "gen-2"]);
    assert!(temp_entries(root.path()).is_empty());
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(closes(&outcome.batches), vec![71_000]);
}

/// Two writers genuinely concurrent: both threads hit `commit_partition` at the
/// same instant with the same `expected_prev`. The partition lock serialises
/// them, exactly one lands, and the loser's bytes are kept as evidence while the
/// winner's data verifies byte for byte.
#[test]
fn concurrent_writers_produce_one_winner_and_one_quarantine() {
    let root = TempRoot::new("commit-race");
    let seed = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS)).expect("gen 1");

    let barrier = Arc::new(Barrier::new(2));
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = [("writer-a", 71_000_i64), ("writer-b", 72_000_i64)]
            .into_iter()
            .map(|(writer, close)| {
                let barrier = Arc::clone(&barrier);
                let root = root.path();
                scope.spawn(move || {
                    let batches = [bars_batch(&[bar("KRX:005930", 2, close, 0)])];
                    barrier.wait();
                    let outcome =
                        commit_partition(&request(root, &batches, 1, writer, &NO_REVISIONS));
                    (writer, close, outcome)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("thread"))
            .collect::<Vec<_>>()
    });

    let winners: Vec<_> = results
        .iter()
        .filter(|(_, _, outcome)| outcome.is_ok())
        .collect();
    assert_eq!(winners.len(), 1, "exactly one writer may land: {results:?}");
    let (winner, winning_close, winning_outcome) = winners[0];
    let manifest = winning_outcome.as_ref().expect("winner");
    assert_eq!(manifest.generation(), 2);
    assert_eq!(manifest.writer_id(), *winner);

    let loser = results
        .iter()
        .find(|(_, _, outcome)| outcome.is_err())
        .expect("one loser");
    let err = loser.2.as_ref().expect_err("loser");
    assert!(
        matches!(
            err,
            LakeError::GenerationConflict {
                expected: 1,
                found: Some(2),
                quarantined: Some(_),
                single_writer_violation: true,
            }
        ),
        "{err}"
    );
    assert_eq!(quarantine_entries(root.path()).len(), 1);

    // The winner's data is intact: same digest, same rows, nothing quarantined.
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert!(outcome.quarantined.is_empty());
    assert_eq!(closes(&outcome.batches), vec![*winning_close]);
    let on_disk =
        stock_lake::reader::read_manifest_at(root.path(), DATASET, PARTITION, 2).expect("manifest");
    assert_eq!(on_disk.files()[0].sha256(), manifest.files()[0].sha256());
    assert_eq!(generation_dirs(root.path()), vec!["gen-1", "gen-2"]);
}

/// A duplicate key is refused before anything is written, and the refusal leaves
/// no trace at all.
#[test]
fn duplicate_key_commits_nothing() {
    let root = TempRoot::new("commit-duplicate");
    let seed = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(root.path(), &seed, 0, "ingest-kr", &NO_REVISIONS)).expect("gen 1");

    // Same instrument, same interval, same revision in two different batches.
    let duplicated = [
        bars_batch(&[bar("KRX:005930", 2, 71_000, 1)]),
        bars_batch(&[bar("KRX:005930", 2, 72_000, 1)]),
    ];
    let err = commit_partition(&request(
        root.path(),
        &duplicated,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect_err("duplicate key");
    assert!(
        matches!(
            &err,
            LakeError::DuplicateKey { first: 0, second: 1, columns, .. }
                if columns == "instrument_id,ts_ns,revision"
        ),
        "{err}"
    );

    assert_eq!(current(root.path()), Some(1));
    assert_eq!(generation_dirs(root.path()), vec!["gen-1"]);
    assert!(temp_entries(root.path()).is_empty());
    assert_eq!(manifest_entries(root.path()), vec!["gen-0000000001.json"]);

    // Two revisions of the same interval are *not* duplicates.
    let revised = [bars_batch(&[
        bar("KRX:005930", 2, 71_000, 1),
        bar("KRX:005930", 2, 72_000, 2),
    ])];
    commit_partition(&request(
        root.path(),
        &revised,
        1,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("revisions are distinct rows");
}

/// Data is checked against the schema its `schema_version` names, not against
/// whatever the caller handed in.
#[test]
fn data_is_bound_to_the_schema_contract() {
    let root = TempRoot::new("commit-schema");

    // One column claiming to be bars.v1.
    let one_column = RecordBatch::try_from_iter(vec![(
        "instrument_id",
        Arc::new(StringArray::from(vec!["KRX:005930"])) as ArrayRef,
    )])
    .expect("one column batch");
    let single = [one_column.clone()];
    let err = commit_partition(&request(
        root.path(),
        &single,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect_err("a one-column batch is not bars.v1");
    assert!(
        matches!(&err, LakeError::SchemaMismatch { reason } if reason.contains("expected 14 columns")),
        "{err}"
    );

    // Batches that disagree with each other are caught by the same rule.
    let mixed = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)]), one_column];
    let err = commit_partition(&request(root.path(), &mixed, 0, "ingest-kr", &NO_REVISIONS))
        .expect_err("mixed schemas");
    assert!(matches!(err, LakeError::SchemaMismatch { .. }), "{err}");

    // An unknown version resolves to no contract at all.
    let bars = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    let unknown = CommitRequest {
        schema_version: "bars.v999",
        ..request(root.path(), &bars, 0, "ingest-kr", &NO_REVISIONS)
    };
    let err = commit_partition(&unknown).expect_err("unknown schema version");
    assert!(
        matches!(err, LakeError::UnknownSchemaVersion { .. }),
        "{err}"
    );

    assert_eq!(current(root.path()), None, "no refusal created content");
}

/// An unkeyed commit cannot tell a retry from a duplicate, and an empty commit
/// cannot tell "no data" from "nothing to say".
#[test]
fn unkeyed_and_empty_commits_are_refused() {
    let root = TempRoot::new("commit-arguments");
    let batches = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];

    let unkeyed = CommitRequest {
        key_columns: &[],
        ..request(root.path(), &batches, 0, "ingest-kr", &NO_REVISIONS)
    };
    assert!(
        matches!(
            commit_partition(&unkeyed),
            Err(LakeError::InvalidArgument { .. })
        ),
        "an unkeyed commit must be refused"
    );

    let empty: [RecordBatch; 0] = [];
    assert!(
        matches!(
            commit_partition(&request(root.path(), &empty, 0, "ingest-kr", &NO_REVISIONS)),
            Err(LakeError::EmptyCommit)
        ),
        "an empty commit must be refused"
    );

    let unknown_column = CommitRequest {
        key_columns: &["instrument_id", "no_such_column"],
        ..request(root.path(), &batches, 0, "ingest-kr", &NO_REVISIONS)
    };
    assert!(
        matches!(
            commit_partition(&unknown_column),
            Err(LakeError::UnknownKeyColumn { .. })
        ),
        "a key column that is not in the schema must be refused"
    );
}

/// The partition argument is the path *below* the dataset. A
/// `stock_domain::lake` path, a repeated dataset segment or a reserved layout
/// name are all refused rather than silently nested.
#[test]
fn partition_paths_are_bound_to_the_domain_layout() {
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;

    // The period segment is `date=` for an intraday grain and `period=` for a
    // month or a year. This crate never parses either: both have to survive
    // `check_relative` and come back as the partition below the dataset.
    let intraday = stock_domain::lake::bars_partition(MarketId::Kr, Timeframe::M5, "2026-09-20")
        .expect("domain partition");
    assert_eq!(
        intraday,
        "lake/canonical/bars/market=KR/tf=M5/date=2026-09-20"
    );
    assert_eq!(
        layout::from_domain_partition("bars", &intraday).expect("strip the lake root"),
        "market=KR/tf=M5/date=2026-09-20"
    );

    let domain = stock_domain::lake::bars_partition(MarketId::Kr, Timeframe::D1, "2026-09-20")
        .expect("domain partition");
    assert_eq!(domain, "lake/canonical/bars/market=KR/tf=D1/period=2026-09");
    assert_eq!(
        layout::from_domain_partition("bars", &domain).expect("strip the lake root"),
        "market=KR/tf=D1/period=2026-09"
    );
    layout::check_relative("partition", "market=KR/tf=W1/period=2026")
        .expect("a year period is a partition name like any other");
    assert!(
        layout::from_domain_partition("features", &domain).is_err(),
        "the dataset has to match the path"
    );

    let root = TempRoot::new("commit-paths");
    for bad in [
        "lake/canonical/bars/market=KR/tf=D1/date=2026-09-20",
        "bars/market=KR/tf=D1/date=2026-09-20",
        "market=KR/_manifests/date=2026-09-20",
        "market=KR/gen-1/date=2026-09-20",
        "market=KR/CURRENT",
        "market=KR/_lock",
    ] {
        let err =
            layout::partition_dir(root.path(), DATASET, bad).expect_err("{bad} must be refused");
        assert!(
            matches!(err, LakeError::InvalidArgument { .. }),
            "{bad}: {err}"
        );
    }
}

/// Orphaned temp output and a generation directory nothing points at are
/// invisible, because the reader follows `CURRENT` rather than the directory
/// listing.
#[test]
fn orphans_and_future_generations_are_invisible() {
    let root = TempRoot::new("commit-orphans");
    let batches = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("gen 1");

    let partition = partition_dir(root.path());
    let orphan_temp = partition.join(layout::TEMP_DIR).join("ghost-writer-1-0");
    fs::create_dir_all(&orphan_temp).expect("orphan temp");
    fs::write(orphan_temp.join("part-0000.parquet"), b"not parquet").expect("orphan file");

    let future = partition.join("gen-99");
    fs::create_dir_all(&future).expect("future gen");
    fs::copy(
        partition.join("gen-1").join("part-0000.parquet"),
        future.join("part-0000.parquet"),
    )
    .expect("future file");

    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 1);
    assert!(outcome.quarantined.is_empty());
    assert_eq!(closes(&outcome.batches), vec![70_000]);
}

/// One unreadable file does not take the partition down with it: the other file
/// is returned and the damage is named.
#[test]
fn one_corrupt_file_is_quarantined_and_the_rest_is_returned() {
    let root = TempRoot::new("commit-corrupt");
    let batches = [
        bars_batch(&[bar("KRX:005930", 1, 70_000, 0)]),
        bars_batch(&[bar("KRX:000660", 1, 180_000, 0)]),
    ];
    let manifest = commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("gen 1");
    assert_eq!(manifest.files().len(), 2);

    let generation_dir = layout::generation_dir(&partition_dir(root.path()), 1);
    fs::write(
        generation_dir.join("part-0001.parquet"),
        b"this is not parquet",
    )
    .expect("corrupt the second file");

    // Even without digests the corruption is caught, by the decoder.
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::None).expect("read");
    assert_eq!(
        rows_of(&outcome.batches),
        vec![("KRX:005930".to_string(), 1, 70_000, 0)]
    );
    assert_eq!(outcome.quarantined.len(), 1);
    assert_eq!(outcome.quarantined[0].path, "gen-1/part-0001.parquet");
    assert!(
        matches!(
            outcome.quarantined[0].reason,
            QuarantineReason::Unreadable(_)
        ),
        "{:?}",
        outcome.quarantined[0]
    );

    // With digests it is caught before the decoder ever sees it.
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.num_rows(), 1);
    assert!(matches!(
        outcome.quarantined[0].reason,
        QuarantineReason::ChecksumMismatch { .. }
    ));

    // A deleted file is quarantined as missing, not silently dropped.
    fs::remove_file(generation_dir.join("part-0001.parquet")).expect("remove");
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::None).expect("read");
    assert_eq!(outcome.quarantined[0].reason, QuarantineReason::Missing);
}

/// The difference `Verify::Sha256` makes, and why it is the default: a file
/// replaced by a *valid* Parquet of the same shape and row count is invisible to
/// the decoder and obvious to the digest.
#[test]
fn only_the_digest_catches_a_silently_substituted_file() {
    let real = TempRoot::new("commit-verify-real");
    let decoy = TempRoot::new("commit-verify-decoy");
    let truth = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    let lie = [bars_batch(&[bar("KRX:005930", 1, 99_999, 0)])];
    commit_partition(&request(real.path(), &truth, 0, "ingest-kr", &NO_REVISIONS))
        .expect("real gen 1");
    commit_partition(&request(decoy.path(), &lie, 0, "ingest-kr", &NO_REVISIONS))
        .expect("decoy gen 1");

    fs::copy(
        layout::generation_dir(&partition_dir(decoy.path()), 1).join("part-0000.parquet"),
        layout::generation_dir(&partition_dir(real.path()), 1).join("part-0000.parquet"),
    )
    .expect("substitute the file");

    // Opt-out verification cannot tell: it decodes, and the row count matches.
    let outcome = read_partition(real.path(), DATASET, PARTITION, Verify::None).expect("read");
    assert!(outcome.quarantined.is_empty());
    assert_eq!(
        closes(&outcome.batches),
        vec![99_999],
        "wrong values, clean read"
    );

    // The default does.
    assert_eq!(Verify::default(), Verify::Sha256);
    let outcome = read_partition(real.path(), DATASET, PARTITION, Verify::default()).expect("read");
    assert!(outcome.batches.is_empty());
    assert!(matches!(
        outcome.quarantined[0].reason,
        QuarantineReason::ChecksumMismatch { .. }
    ));
}

/// `CURRENT` naming a generation with no manifest is an inconsistent lake, not
/// an empty one. A manifest from another partition is not followed either.
#[test]
fn manifest_must_exist_and_belong_here() {
    let root = TempRoot::new("commit-manifest-identity");
    let batches = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("gen 1");

    // A manifest for a different trading date, dropped into this partition.
    let other = TempRoot::new("commit-manifest-other");
    let other_partition = "market=KR/tf=D1/date=2026-09-21";
    let other_request = CommitRequest {
        partition: other_partition,
        ..request(other.path(), &batches, 0, "ingest-kr", &NO_REVISIONS)
    };
    commit_partition(&other_request).expect("other partition gen 1");
    let foreign = layout::manifest_path(
        &layout::partition_dir(other.path(), DATASET, other_partition).expect("path"),
        1,
    );
    fs::copy(
        &foreign,
        layout::manifest_path(&partition_dir(root.path()), 1),
    )
    .expect("plant the foreign manifest");

    let err = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect_err("foreign");
    assert!(
        matches!(
            &err,
            LakeError::ManifestPartitionMismatch { expected, found }
                if expected.ends_with("date=2026-09-20") && found.ends_with("date=2026-09-21")
        ),
        "{err}"
    );

    fs::remove_file(layout::manifest_path(&partition_dir(root.path()), 1))
        .expect("remove manifest");
    let err =
        read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect_err("no manifest");
    assert!(
        matches!(err, LakeError::ManifestMissing { generation: 1, .. }),
        "{err}"
    );
}

/// A `CURRENT` that is not a generation number is never downgraded to
/// "nothing committed".
#[test]
fn corrupt_current_is_an_error() {
    let root = TempRoot::new("commit-corrupt-current");
    let batches = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("gen 1");

    fs::write(layout::current_path(&partition_dir(root.path())), b"\0\0").expect("corrupt CURRENT");
    let err = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256)
        .expect_err("corrupt CURRENT");
    assert!(matches!(err, LakeError::CorruptCurrent { .. }), "{err}");
}

/// A live lock is a refusal, not a race. `COMMIT_KEY` is exercised through the
/// public request so the constant stays used here too.
#[test]
fn a_held_lock_refuses_a_second_writer() {
    let root = TempRoot::new("commit-locked");
    let partition = partition_dir(root.path());
    layout::create_dir_all(&partition).expect("partition");
    let held = PartitionLock::acquire(&partition, "holder", std::time::Duration::ZERO)
        .expect("take the lock");

    let batches = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    let mut blocked = request(root.path(), &batches, 0, "ingest-kr", &NO_REVISIONS);
    blocked.key_columns = &COMMIT_KEY;
    let err = stock_lake::commit::commit_partition_with(&blocked, stock_lake::FailPoint::None)
        .expect_err("the partition is locked");
    match err {
        LakeError::PartitionLocked { partition, holder } => {
            assert!(holder.contains("holder"), "{holder}");
            // The refusal names the partition it came from (10-23 named only the holder).
            assert!(partition.contains("date=2026-09-20"), "{partition}");
        }
        other => panic!("expected PartitionLocked, got {other}"),
    }

    drop(held);
    commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("the lock is free again");
}

/// The liveness contract has a bound, not a hope: **one heartbeat per row
/// group**, and the row group is `heartbeat_rows` (default
/// [`stock_lake::HEARTBEAT_ROWS`]).
///
/// Without this the encoder is opaque — a single 8,500-symbol batch is one
/// `write` call, and a recovery running beside it would see a lock that had not
/// moved since the commit started. Splitting the encode into row groups makes
/// the worst-case gap between beats "one row group", which is seconds.
#[test]
fn encoding_beats_once_per_row_group() {
    let root = TempRoot::new("commit-heartbeat");
    const ROWS: usize = 1_000_000;
    const GROUP: usize = 50_000;
    let expected_groups = ROWS.div_ceil(GROUP);

    let batches = [common::bars_batch_of(ROWS)];
    let paced = CommitRequest {
        heartbeat_rows: Some(GROUP),
        ..request(root.path(), &batches, 0, "ingest-kr", &NO_REVISIONS)
    };

    let before = layout::beat_count();
    let manifest = commit_partition(&paced).expect("commit a million rows");
    let beats = layout::beat_count() - before;

    assert_eq!(manifest.total_rows(), ROWS as u64);
    assert!(
        beats >= expected_groups as u64,
        "expected at least {expected_groups} heartbeats for {ROWS} rows at {GROUP} per group, saw {beats}"
    );

    // The row-group count is the noise-free half of the same claim: the beats
    // are not incidental, they are one per group the encoder closed.
    let file = std::fs::File::open(
        layout::generation_dir(&partition_dir(root.path()), 1).join(manifest.files()[0].path()),
    )
    .expect("open the parquet");
    let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
        .expect("parquet metadata");
    assert_eq!(
        reader.metadata().num_row_groups(),
        expected_groups,
        "one row group per heartbeat"
    );

    // A zero-row group would mean no progress at all.
    let bad = CommitRequest {
        heartbeat_rows: Some(0),
        ..request(root.path(), &batches, 0, "ingest-kr", &NO_REVISIONS)
    };
    assert!(
        matches!(
            commit_partition(&bad),
            Err(LakeError::InvalidArgument { .. })
        ),
        "a zero row group is refused"
    );

    // The default is the documented constant, and it is below the domain cap.
    assert_eq!(stock_lake::HEARTBEAT_ROWS, 131_072);
    let (unit, cap) = (
        stock_lake::HEARTBEAT_ROWS,
        stock_domain::lake::TARGET_ROW_GROUP_ROWS,
    );
    assert!(unit < cap, "the beat unit must fit inside the writer cap");
    assert_eq!(stock_lake::recover::DEFAULT_STALE_LOCK_NS, 30_000_000_000);
}
