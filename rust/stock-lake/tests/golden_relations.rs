//! Golden: `relations.v1` bound to the lake (DAT-24).
//!
//! The edge rows round-trip through Parquet under their own `source=/period=`
//! partition; a row filed under another source's partition, a projection that
//! is not canonical JSON, and a restatement whose target no generation holds
//! never become a generation.

mod common;

use arrow::array::RecordBatch;
use common::TempRoot;
use sha2::{Digest, Sha256};
use stock_domain::canonical::{RelationRow, relations_batch};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::schema;

const REVISIONS: [String; 0] = [];
/// 2026-10-03T00:00:00Z.
const RELEASED: i64 = 1_791_000_000_000_000_000;

fn commit(
    root: &std::path::Path,
    partition: &str,
    batch: &RecordBatch,
    expected_prev: u64,
) -> Result<u64, LakeError> {
    let batches = [batch.clone()];
    commit_partition(&CommitRequest {
        root,
        dataset: "relations",
        partition,
        batches: &batches,
        schema_version: schema::RELATIONS_V1,
        key_columns: &["edge_id"],
        expected_prev,
        writer_id: "ingest-relations",
        source_revisions: &REVISIONS,
        heartbeat_rows: None,
    })
    .map(|manifest| manifest.generation())
}

fn edge<'a>(attrs: &'a str, digest: &'a [u8], edge_id: &'a str) -> RelationRow<'a> {
    RelationRow {
        edge_id,
        source_id: "hp_tnic3",
        source_edge_id: "2023:001690:012141",
        relation_kind: "COMPETITOR",
        source_relation_kind: Some("TNIC3"),
        src_node: "gvkey:001690",
        src_instrument_id: Some("US-000000015"),
        dst_node: "gvkey:012141",
        dst_instrument_id: None,
        period: "2023",
        weight_raw: Some(812),
        weight_scale: Some(4),
        occurred_at_ns: None,
        available_at_ns: Some(RELEASED),
        available_date: None,
        availability_policy: "EXACT",
        ingested_at_ns: RELEASED + 1_000_000_000,
        revision: 0,
        supersedes: None,
        attrs_json: attrs,
        attrs_sha256: digest,
        quality: "HEALTHY",
    }
}

#[test]
fn edges_round_trip_under_their_source_and_year() {
    let root = TempRoot::new("relations-round-trip");
    let attrs = r#"{"release":"tnic3_data.zip"}"#;
    let sha = Sha256::digest(attrs.as_bytes()).to_vec();
    let batch = relations_batch(&[edge(attrs, &sha, "hp_tnic3:a:0")]).expect("valid edge");
    let partition = "source=hp_tnic3/period=2023";
    assert_eq!(
        commit(root.path(), partition, &batch, 0).expect("commit"),
        1
    );
    let outcome =
        read_partition(root.path(), "relations", partition, Verify::Sha256).expect("read");
    assert_eq!(outcome.batches[0], batch);

    // A restatement (new score) is the next revision of the same logical edge,
    // proven against the committed generation.
    let restated = RelationRow {
        weight_raw: Some(900),
        revision: 1,
        supersedes: Some("hp_tnic3:a:0"),
        ..edge(attrs, &sha, "hp_tnic3:a:1")
    };
    let both = relations_batch(&[edge(attrs, &sha, "hp_tnic3:a:0"), restated]).expect("lineage");
    assert_eq!(commit(root.path(), partition, &both, 1).expect("commit"), 2);
}

#[test]
fn misplaced_or_non_canonical_or_orphan_rows_are_refused() {
    let root = TempRoot::new("relations-refusals");
    let attrs = r#"{"release":"tnic3_data.zip"}"#;
    let sha = Sha256::digest(attrs.as_bytes()).to_vec();
    let batch = relations_batch(&[edge(attrs, &sha, "hp_tnic3:a:0")]).expect("valid edge");
    let wrong = commit(root.path(), "source=hp_vtnic10/period=2023", &batch, 0)
        .expect_err("another source's partition");
    assert!(
        matches!(wrong, LakeError::InvalidArgument { .. }),
        "{wrong:?}"
    );

    let spaced = r#"{ "release": "tnic3_data.zip" }"#;
    let spaced_sha = Sha256::digest(spaced.as_bytes()).to_vec();
    let loose = relations_batch(&[edge(spaced, &spaced_sha, "hp_tnic3:a:0")]).expect("row rules");
    match commit(root.path(), "source=hp_tnic3/period=2023", &loose, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("attrs_json")),
        other => panic!("non-canonical attrs must be refused, got {other:?}"),
    }

    let orphan = RelationRow {
        revision: 1,
        supersedes: Some("hp_tnic3:missing:0"),
        ..edge(attrs, &sha, "hp_tnic3:a:1")
    };
    let orphan = relations_batch(&[orphan]).expect("row rules pass in isolation");
    match commit(root.path(), "source=hp_tnic3/period=2023", &orphan, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("supersedes")),
        other => panic!("an orphan restatement must be refused, got {other:?}"),
    }
}
