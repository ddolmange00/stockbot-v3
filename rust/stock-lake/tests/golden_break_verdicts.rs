//! Golden: `break_verdicts.v1` bound to the lake — a fact-checked verdict on
//! one session's close-ratio break, keyed by the permanent id
//! (`stock_domain::canonical::BREAK_VERDICTS_DATASET`, owner decision
//! 2026-10-10).
//!
//! Rows round-trip through Parquet under `market=<M>/period=<session year>`; a
//! re-check is the next revision proven against the committed generation; a
//! ticker in the id column, an unknown verdict, a verdict without a URL, a
//! check dated before the session it judges, an id its own fields do not make,
//! a row filed under another year and an orphan re-check never become a
//! generation.

mod common;

use arrow::array::RecordBatch;
use common::TempRoot;
use stock_domain::canonical::{
    BreakVerdictRow, break_verdict_id, break_verdicts_batch, visit_break_verdict_rows,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::schema;

const REVISIONS: [String; 0] = [];
/// 2026-06-02 as days since the epoch.
const SESSION: i32 = 20_606;
/// 2026-10-10 08:32 UTC, when the evidence was read.
const CHECKED: i64 = 1_791_621_120_000_000_000;
const PARTITION: &str = "market=US/period=2026";

fn commit(
    root: &std::path::Path,
    partition: &str,
    batch: &RecordBatch,
    expected_prev: u64,
) -> Result<u64, LakeError> {
    let batches = [batch.clone()];
    commit_partition(&CommitRequest {
        root,
        dataset: "break_verdicts",
        partition,
        batches: &batches,
        schema_version: schema::BREAK_VERDICTS_V1,
        key_columns: &["verdict_id"],
        expected_prev,
        writer_id: "stockbot_io.break_verdicts",
        source_revisions: &REVISIONS,
        heartbeat_rows: None,
    })
    .map(|manifest| manifest.generation())
}

fn verdict<'a>(id: &'a str, revision: u32, supersedes: Option<&'a str>) -> BreakVerdictRow<'a> {
    BreakVerdictRow {
        verdict_id: id,
        market: "US",
        instrument_id: "US-000000123",
        ticker: "ABVX",
        id_resolved_at: "CHECK",
        session_date: SESSION,
        verdict: "REAL_MOVE",
        evidence_url: "https://www.axios.com/2026/06/02/abivax-stock-bowel-disease",
        evidence_kind: "news",
        evidence_summary: "Abivax ADS fell 44.1% after rare malignancy cases were reported.",
        confidence: "HIGH",
        checker: "fact-check batch A",
        notes: None,
        source_id: "fact_check",
        source_revision: "verdicts.csv@sha256:ab12",
        checked_at_ns: CHECKED,
        available_at_ns: CHECKED,
        ingested_at_ns: CHECKED + 3_600_000_000_000,
        revision,
        supersedes,
    }
}

fn id(revision: u32) -> String {
    break_verdict_id("US", "US-000000123", "2026-06-02", revision)
}

#[test]
fn verdicts_round_trip_under_their_market_and_session_year() {
    let root = TempRoot::new("break-verdicts-round-trip");
    let first = id(0);
    assert_eq!(first, "US:US-000000123:2026-06-02:r0");
    let batch = break_verdicts_batch(&[verdict(&first, 0, None)]).expect("a valid verdict");
    assert_eq!(
        commit(root.path(), PARTITION, &batch, 0).expect("commit"),
        1
    );
    let outcome =
        read_partition(root.path(), "break_verdicts", PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.batches[0], batch);
    let mut seen = Vec::new();
    visit_break_verdict_rows(&outcome.batches[0], |row| {
        seen.push((
            row.instrument_id.to_owned(),
            row.session_date,
            row.verdict.to_owned(),
            row.available_at_ns,
        ));
        Ok(())
    })
    .expect("the reader's rows validate");
    assert_eq!(
        seen,
        [(
            "US-000000123".to_owned(),
            SESSION,
            "REAL_MOVE".to_owned(),
            CHECKED
        )]
    );

    // A re-check that reads the evidence differently is the next revision of
    // the same verdict, proven against the committed generation.
    let second = id(1);
    let rechecked = BreakVerdictRow {
        verdict: "DATA_ERROR",
        checked_at_ns: CHECKED + 86_400_000_000_000,
        available_at_ns: CHECKED + 86_400_000_000_000,
        ingested_at_ns: CHECKED + 90_000_000_000_000,
        ..verdict(&second, 1, Some(&first))
    };
    let both = break_verdicts_batch(&[verdict(&first, 0, None), rechecked]).expect("lineage");
    assert_eq!(commit(root.path(), PARTITION, &both, 1).expect("commit"), 2);
}

/// A ticker neither the judged session nor the check instant resolves is resolved at
/// its D1 lane's last bar (`LANE`, lead 2026-10-11): such a row is the dataset's and
/// round-trips like any other.
#[test]
fn a_lane_resolved_verdict_round_trips() {
    let root = TempRoot::new("break-verdicts-lane");
    let first = id(0);
    let lane = BreakVerdictRow {
        id_resolved_at: "LANE",
        ..verdict(&first, 0, None)
    };
    let batch = break_verdicts_batch(&[lane]).expect("a LANE verdict");
    assert_eq!(
        commit(root.path(), PARTITION, &batch, 0).expect("commit"),
        1
    );
    let outcome =
        read_partition(root.path(), "break_verdicts", PARTITION, Verify::Sha256).expect("read");
    let mut resolved = Vec::new();
    visit_break_verdict_rows(&outcome.batches[0], |row| {
        resolved.push(row.id_resolved_at.to_owned());
        Ok(())
    })
    .expect("the reader's rows validate");
    assert_eq!(resolved, ["LANE"]);
}

#[test]
fn a_row_that_is_not_this_datasets_is_refused() {
    let first = id(0);
    let refused = |row: BreakVerdictRow<'_>, field: &str| match break_verdicts_batch(&[row]) {
        Err(error) => assert!(error.to_string().contains(field), "{field}: {error}"),
        Ok(_) => panic!("{field} must be refused"),
    };
    // Keyed by the permanent id: a ticker in the id column is unresolved.
    let by_ticker = break_verdict_id("US", "ABVX", "2026-06-02", 0);
    refused(
        BreakVerdictRow {
            instrument_id: "ABVX",
            ..verdict(&by_ticker, 0, None)
        },
        "instrument_id",
    );
    // A KR id is not a US verdict's.
    let kr = break_verdict_id("US", "KR-000000001", "2026-06-02", 0);
    refused(
        BreakVerdictRow {
            instrument_id: "KR-000000001",
            ..verdict(&kr, 0, None)
        },
        "instrument_id",
    );
    refused(
        BreakVerdictRow {
            id_resolved_at: "TODAY",
            ..verdict(&first, 0, None)
        },
        "id_resolved_at",
    );
    refused(
        BreakVerdictRow {
            verdict: "UNVERIFIED",
            ..verdict(&first, 0, None)
        },
        "verdict",
    );
    refused(
        BreakVerdictRow {
            evidence_url: "see notes",
            ..verdict(&first, 0, None)
        },
        "evidence_url",
    );
    refused(
        BreakVerdictRow {
            evidence_summary: " ",
            ..verdict(&first, 0, None)
        },
        "evidence_summary",
    );
    refused(
        BreakVerdictRow {
            confidence: "SURE",
            ..verdict(&first, 0, None)
        },
        "confidence",
    );
    // A session cannot be judged before it traded (PIT).
    refused(
        BreakVerdictRow {
            checked_at_ns: 1_780_315_200_000_000_000,
            available_at_ns: 1_780_315_200_000_000_000,
            ..verdict(&first, 0, None)
        },
        "checked_at_ns",
    );
    // Knowable from the check, never earlier; committed after it.
    refused(
        BreakVerdictRow {
            available_at_ns: CHECKED - 1,
            ..verdict(&first, 0, None)
        },
        "available_at_ns",
    );
    refused(
        BreakVerdictRow {
            ingested_at_ns: CHECKED - 1,
            ..verdict(&first, 0, None)
        },
        "ingested_at_ns",
    );
    // The id is its fields', never a writer's own.
    refused(verdict("abvx-0602", 0, None), "verdict_id");
}

#[test]
fn a_misplaced_or_orphan_row_never_becomes_a_generation() {
    let root = TempRoot::new("break-verdicts-refusals");
    let first = id(0);
    let batch = break_verdicts_batch(&[verdict(&first, 0, None)]).expect("a valid verdict");
    match commit(root.path(), "market=US/period=2025", &batch, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("session_date")),
        other => panic!("another year's partition must be refused, got {other:?}"),
    }
    match commit(root.path(), "market=KR/period=2026", &batch, 0) {
        Err(LakeError::InvalidArgument { .. }) => {}
        other => panic!("another market's partition must be refused, got {other:?}"),
    }
    let second = id(1);
    let orphan = break_verdicts_batch(&[verdict(&second, 1, Some(&first))])
        .expect("row rules pass in isolation");
    match commit(root.path(), PARTITION, &orphan, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("supersedes")),
        other => panic!("an orphan re-check must be refused, got {other:?}"),
    }
}
