//! `read_partition_where`: one value of a string column out of a committed
//! partition — the rows a whole read keeps for that value, verified the same
//! way, without decoding the row groups that cannot hold it.

mod common;

use std::fs;

use common::{
    PARTITION, TempRoot, bar, bars_batch, generation_files, partition_dir, request, rows_of,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{
    GenerationFiles, QuarantineReason, StringEq, Verify, read_files_where, read_manifest_at,
    read_partition, read_partition_where,
};

const NO_REVISIONS: [String; 0] = [];

/// Three instruments, two rows each, sorted, two rows a row group: three groups.
fn committed(root: &TempRoot) {
    let rows = [
        bar("000660", 1_000, 120_000, 0),
        bar("000660", 2_000, 121_000, 0),
        bar("005930", 1_000, 70_000, 0),
        bar("005930", 2_000, 70_500, 1),
        bar("035420", 1_000, 200_000, 0),
        bar("035420", 2_000, 201_000, 0),
    ];
    let batches = [bars_batch(&rows)];
    let commit = CommitRequest {
        heartbeat_rows: Some(2),
        ..request(root.path(), &batches, 0, "ingest-kr", &NO_REVISIONS)
    };
    commit_partition(&commit).expect("commit");
}

fn only(value: &str) -> StringEq<'_> {
    StringEq {
        column: "instrument_id",
        value,
    }
}

#[test]
fn one_instrument_is_the_rows_a_whole_read_keeps_for_it() {
    let root = TempRoot::new("read-where");
    committed(&root);
    let whole = read_partition(root.path(), "bars", PARTITION, Verify::Sha256).expect("whole");
    for value in ["000660", "005930", "035420", "999999"] {
        let some =
            read_partition_where(root.path(), "bars", PARTITION, Verify::Sha256, only(value))
                .expect("filtered");
        assert_eq!(some.generation, whole.generation);
        assert!(some.quarantined.is_empty());
        let expected: Vec<_> = rows_of(&whole.batches)
            .into_iter()
            .filter(|row| row.0 == value)
            .collect();
        assert_eq!(rows_of(&some.batches), expected, "{value}");
    }
    let middle = read_partition_where(
        root.path(),
        "bars",
        PARTITION,
        Verify::Sha256,
        only("005930"),
    )
    .expect("filtered");
    assert_eq!(middle.num_rows(), 2);
}

/// Instruments of [`paged`], in sort order.
const PAGED: [&str; 6] = ["000100", "000200", "000300", "000400", "000500", "000600"];

/// 60,000 rows of [`PAGED`] in one commit — `sorted` = 10,000 consecutive rows an instrument
/// (a minute day as the backfill writes it), else the instruments in turn row by row (a hash
/// bucket of the REST tape) — in row groups of `group_rows`: each row group spans several pages
/// (the writer's 20,000-row page limit), so a page's statistics can exclude an instrument its
/// row group's cannot.
fn paged(root: &TempRoot, sorted: bool, group_rows: usize) {
    let rows: Vec<_> = (0..60_000_usize)
        .map(|i| {
            let instrument = if sorted {
                PAGED[i / 10_000]
            } else {
                PAGED[i % PAGED.len()]
            };
            bar(
                instrument,
                i as i64,
                70_000 + (i % 977) as i64,
                (i % 3) as u32,
            )
        })
        .collect();
    let batches = [bars_batch(&rows)];
    let commit = CommitRequest {
        heartbeat_rows: Some(group_rows),
        ..request(root.path(), &batches, 0, "ingest-kr", &NO_REVISIONS)
    };
    commit_partition(&commit).expect("commit");
}

/// 2026-10-30 (page statistics and a row filter): over files whose row groups span several
/// pages — sorted (pages of other instruments skipped) or interleaved (no page skipped) — each
/// instrument, one between two of them inside a page's bounds, and ones outside every bound, read
/// as exactly the rows the whole read keeps for it, in the same order.
#[test]
fn pages_that_cannot_hold_the_value_are_skipped_without_losing_a_row() {
    for (tag, sorted, group_rows) in [
        ("sorted-one-group", true, 131_072),
        ("sorted-groups", true, 25_000),
        ("interleaved", false, 131_072),
    ] {
        let root = TempRoot::new(&format!("read-where-{tag}"));
        paged(&root, sorted, group_rows);
        let whole = read_partition(root.path(), "bars", PARTITION, Verify::Sha256).expect("whole");
        assert!(whole.quarantined.is_empty());
        let all = rows_of(&whole.batches);
        assert_eq!(all.len(), 60_000);
        for value in PAGED
            .iter()
            .copied()
            .chain(["000150", "000350", "000000", "999999"])
        {
            let some =
                read_partition_where(root.path(), "bars", PARTITION, Verify::Sha256, only(value))
                    .expect("filtered");
            assert_eq!(some.generation, whole.generation, "{tag} {value}");
            assert!(some.quarantined.is_empty(), "{tag} {value}");
            let expected: Vec<_> = all.iter().filter(|row| row.0 == value).cloned().collect();
            assert_eq!(rows_of(&some.batches), expected, "{tag} {value}");
            let held = PAGED.contains(&value);
            assert_eq!(
                expected.len(),
                if held { 10_000 } else { 0 },
                "{tag} {value}"
            );
        }
    }
}

/// [`read_files_where`] of a generation's [`GenerationFiles`] is [`read_partition_where`] of it;
/// once those files are collected it says they are missing, never an empty success.
#[test]
fn the_files_of_a_known_generation_read_as_the_partition_reads() {
    let root = TempRoot::new("read-files-where");
    committed(&root);
    let manifest =
        read_manifest_at(root.path(), "bars", PARTITION, 1).expect("generation 1 manifest");
    let files = GenerationFiles::of(&manifest);
    assert_eq!(files.generation(), 1);
    assert_eq!(files.total_rows(), manifest.total_rows());
    for value in ["000660", "005930", "035420", "999999"] {
        let by_files =
            read_files_where(root.path(), &files, Verify::Sha256, only(value)).expect("files");
        let by_partition =
            read_partition_where(root.path(), "bars", PARTITION, Verify::Sha256, only(value))
                .expect("partition");
        assert_eq!(by_files.generation, by_partition.generation);
        assert_eq!(
            rows_of(&by_files.batches),
            rows_of(&by_partition.batches),
            "{value}"
        );
        assert!(by_files.quarantined.is_empty());
    }
    fs::remove_dir_all(stock_lake::layout::generation_dir(
        &partition_dir(root.path()),
        1,
    ))
    .expect("collect");
    let gone = read_files_where(root.path(), &files, Verify::Sha256, only("005930")).expect("read");
    assert!(gone.batches.is_empty());
    assert!(
        !gone.quarantined.is_empty()
            && gone
                .quarantined
                .iter()
                .all(|q| q.reason == QuarantineReason::Missing),
        "{:?}",
        gone.quarantined
    );
}

#[test]
fn a_damaged_file_is_quarantined_as_a_whole_read_quarantines_it() {
    let root = TempRoot::new("read-where-damaged");
    committed(&root);
    let file = stock_lake::layout::generation_dir(&partition_dir(root.path()), 1)
        .join(&generation_files(root.path(), 1)[0]);
    let mut bytes = fs::read(&file).expect("file");
    let last = bytes.len() - 20;
    bytes[last] ^= 0xFF;
    fs::write(&file, bytes).expect("damaged");
    let some = read_partition_where(
        root.path(),
        "bars",
        PARTITION,
        Verify::Sha256,
        only("005930"),
    )
    .expect("read");
    assert!(some.batches.is_empty());
    assert!(
        matches!(
            some.quarantined.as_slice(),
            [q] if matches!(q.reason, QuarantineReason::ChecksumMismatch { .. })
        ),
        "{:?}",
        some.quarantined
    );
}

#[test]
fn a_column_that_is_not_a_string_of_the_contract_is_refused() {
    let root = TempRoot::new("read-where-column");
    committed(&root);
    for column in ["ts_ns", "no_such_column"] {
        let err = read_partition_where(
            root.path(),
            "bars",
            PARTITION,
            Verify::Sha256,
            StringEq { column, value: "1" },
        )
        .expect_err("refused");
        assert!(matches!(err, LakeError::InvalidArgument { .. }), "{err}");
    }
}
