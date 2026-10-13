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
    QuarantineReason, StringEq, Verify, read_partition, read_partition_where,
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
