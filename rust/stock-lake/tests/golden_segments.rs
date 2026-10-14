//! Golden: `segments.v1` bound to the lake.
//!
//! Segment rows round-trip through Parquet under their own
//! `source=/period=<fiscal_end year>` partition; a restatement is the next
//! revision proven against the committed generation; a row filed under another
//! source's or another year's partition, a projection that is not canonical
//! JSON, and a restatement whose target no generation holds never become a
//! generation.

mod common;

use arrow::array::RecordBatch;
use common::TempRoot;
use sha2::{Digest, Sha256};
use stock_domain::canonical::{SegmentRow, date32_from_iso, segments_batch};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::schema;

const REVISIONS: [String; 0] = [];
/// 2026-10-03T04:00:00Z.
const RELEASED: i64 = 1_791_000_000_000_000_000;
const PARTITION: &str = "source=dart_business_tables/period=2025";

fn commit(
    root: &std::path::Path,
    partition: &str,
    batch: &RecordBatch,
    expected_prev: u64,
) -> Result<u64, LakeError> {
    let batches = [batch.clone()];
    commit_partition(&CommitRequest {
        root,
        dataset: "segments",
        partition,
        batches: &batches,
        schema_version: schema::SEGMENTS_V1,
        key_columns: &["segment_row_id"],
        expected_prev,
        writer_id: "ingest-segments",
        source_revisions: &REVISIONS,
        heartbeat_rows: None,
    })
    .map(|manifest| manifest.generation())
}

fn day(iso: &str) -> i32 {
    date32_from_iso(iso).expect("iso date")
}

fn row<'a>(attrs: &'a str, digest: &'a [u8], segment_row_id: &'a str) -> SegmentRow<'a> {
    SegmentRow {
        segment_row_id,
        source_id: "dart_business_tables",
        source_revision: "dart:document:20260312000456:9f2c",
        instrument_id: "KR-000000593",
        filing_id: "20260312000456",
        form: "사업보고서",
        fiscal_kind: "FY",
        fiscal_start: day("2025-01-01"),
        fiscal_end: day("2025-12-31"),
        scope: "CONSOLIDATED",
        basis: "DISCLOSED_TABLE",
        axis: "매출 현황|부문|품목",
        member_raw: "반도체|DRAM",
        segment_name: "DRAM",
        metric_id: "매출액",
        value_raw: Some(64_351_000_000_000),
        value_scale: Some(0),
        currency: Some("KRW"),
        share_raw: Some(2157),
        share_scale: Some(2),
        available_at_ns: None,
        available_date: Some(day("2026-03-12")),
        availability_policy: "NEXT_SESSION",
        ingested_at_ns: RELEASED,
        revision: 0,
        supersedes: None,
        attrs_json: attrs,
        attrs_sha256: digest,
        quality: "HEALTHY",
    }
}

#[test]
fn segment_rows_round_trip_under_their_source_and_fiscal_year() {
    let root = TempRoot::new("segments-round-trip");
    let attrs = r#"{"table":"II.3"}"#;
    let sha = Sha256::digest(attrs.as_bytes()).to_vec();
    let batch = segments_batch(&[row(attrs, &sha, "dart:a:0")]).expect("valid row");
    assert_eq!(
        commit(root.path(), PARTITION, &batch, 0).expect("commit"),
        1
    );
    let outcome = read_partition(root.path(), "segments", PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.batches[0], batch);

    // An amended report restates the figure: the next revision of the same
    // logical row, proven against the committed generation.
    let restated = SegmentRow {
        filing_id: "20260401000789",
        value_raw: Some(64_400_000_000_000),
        available_date: Some(day("2026-04-01")),
        revision: 1,
        supersedes: Some("dart:a:0"),
        ..row(attrs, &sha, "dart:a:1")
    };
    let both = segments_batch(&[row(attrs, &sha, "dart:a:0"), restated]).expect("lineage");
    assert_eq!(commit(root.path(), PARTITION, &both, 1).expect("commit"), 2);
}

#[test]
fn misplaced_or_non_canonical_or_orphan_rows_are_refused() {
    let root = TempRoot::new("segments-refusals");
    let attrs = r#"{"table":"II.3"}"#;
    let sha = Sha256::digest(attrs.as_bytes()).to_vec();
    let batch = segments_batch(&[row(attrs, &sha, "dart:a:0")]).expect("valid row");
    for wrong in [
        "source=sec_xbrl_segments/period=2025",
        "source=dart_business_tables/period=2026",
    ] {
        let err = commit(root.path(), wrong, &batch, 0).expect_err(wrong);
        assert!(matches!(err, LakeError::InvalidArgument { .. }), "{err:?}");
    }

    let spaced = r#"{ "table": "II.3" }"#;
    let spaced_sha = Sha256::digest(spaced.as_bytes()).to_vec();
    let loose = segments_batch(&[row(spaced, &spaced_sha, "dart:a:0")]).expect("row rules");
    match commit(root.path(), PARTITION, &loose, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("attrs_json")),
        other => panic!("non-canonical attrs must be refused, got {other:?}"),
    }

    let orphan = SegmentRow {
        revision: 1,
        supersedes: Some("dart:missing:0"),
        ..row(attrs, &sha, "dart:a:1")
    };
    let orphan = segments_batch(&[orphan]).expect("row rules pass in isolation");
    match commit(root.path(), PARTITION, &orphan, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("supersedes")),
        other => panic!("an orphan restatement must be refused, got {other:?}"),
    }
}
