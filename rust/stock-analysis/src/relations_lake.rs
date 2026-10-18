//! The one write path of `relations.v1` for the filings' own customer and supplier tables
//! (RPT-N8): KR `crate::relations_kr` (the 사업보고서's tables), US `crate::customers_us` (the
//! 10-K's tagged concentration disclosure) hand their edges here as [`RelationDraft`]s.
//!
//! * Partition `relations/source=<source>/period=<YYYY of the edge's period>`
//!   (`relations_partition_segment`).
//! * Lineage: an edge is one filing's statement (`source_edge_id` names the filing), so two
//!   filings never share one. An edge the partition holds with the same content (weight, attrs,
//!   both ends' ids, the source's relation label) is not written again; a changed one is the next
//!   revision (`supersedes` = the latest's id). Committed rows never change.
//! * An edge's id: `<source>:<sha256(source_edge_id)[:24]>:<revision>`.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::RecordBatch;
use sha2::{Digest, Sha256};
use stock_domain::canonical::{
    RELATIONS_DATASET, RelationRow, relation_period_year, relations_batch, validate_partition,
    validate_relations_batches, visit_relation_rows,
};
use stock_domain::lake::relations_partition_segment;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::schema::RELATIONS_V1;

use crate::error::{Result, invalid};
use crate::ingest::read_committed;

/// One edge before its revision is known (the columns of `relations.v1` it states).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationDraft {
    /// The source (the partition's `source=`).
    pub source_id: &'static str,
    /// The source's identity of the claim (it names the filing).
    pub source_edge_id: String,
    /// `CUSTOMER` | `SUPPLIER`.
    pub relation_kind: &'static str,
    /// The source's own label of the relation (a column head, a concentration type).
    pub source_relation_kind: Option<String>,
    /// The filer's node.
    pub src_node: String,
    /// The filer's symbol-master id.
    pub src_instrument_id: Option<String>,
    /// The counterparty's node.
    pub dst_node: String,
    /// The counterparty's symbol-master id, when listed and resolved.
    pub dst_instrument_id: Option<String>,
    /// `YYYY-MM-DD` or `YYYY`.
    pub period: String,
    /// The stated share, exact (raw, scale).
    pub weight: Option<(i64, u8)>,
    /// The exact availability (`EXACT`).
    pub available_at_ns: Option<i64>,
    /// The date-only availability (`NEXT_SESSION`).
    pub available_date: Option<i32>,
    /// `EXACT` · `NEXT_SESSION`.
    pub availability_policy: &'static str,
    /// When the document was received.
    pub ingested_at_ns: i64,
    /// The canonical attrs JSON.
    pub attrs_json: String,
}

/// The id of an edge's revision.
pub fn edge_id(source_id: &str, source_edge_id: &str, revision: u32) -> String {
    let digest = hex::encode(Sha256::digest(source_edge_id.as_bytes()));
    format!("{source_id}:{}:{revision}", &digest[..24])
}

/// One partition's write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdgeWrite {
    /// The partition below `relations/`.
    pub partition: String,
    /// Edges offered.
    pub offered: usize,
    /// First revisions written.
    pub added: usize,
    /// Changed edges written as their next revision.
    pub revised: usize,
    /// Edges the partition already held unchanged.
    pub held: usize,
    /// The committed generation (0 on a dry run or with nothing written).
    pub generation: u64,
}

/// What makes an edge's revision differ from the last (`CONTENT_COLUMNS`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Content {
    weight_raw: Option<i64>,
    weight_scale: Option<u8>,
    attrs_sha256: Vec<u8>,
    src_instrument_id: Option<String>,
    dst_instrument_id: Option<String>,
    source_relation_kind: Option<String>,
}

/// Commits `edges` onto their partitions of the canonical lake `root` (module doc) as
/// `writer_id`, the run's `source_revisions` on each generation; `dry_run` counts only.
///
/// # Errors
///
/// A partition that cannot be read, an edge the contract refuses, or a commit the lake refused.
pub fn commit(
    root: &Path,
    edges: &[RelationDraft],
    writer_id: &str,
    source_revisions: &[String],
    dry_run: bool,
) -> Result<Vec<EdgeWrite>> {
    let mut groups: BTreeMap<String, Vec<&RelationDraft>> = BTreeMap::new();
    for edge in edges {
        let year = relation_period_year(&edge.period).map_err(|e| invalid(e.to_string()))?;
        let segment = relations_partition_segment(edge.source_id, year)
            .map_err(|e| invalid(e.to_string()))?;
        groups.entry(segment).or_default().push(edge);
    }
    let mut out = Vec::new();
    for (segment, incoming) in groups {
        let committed = read_committed(root, RELATIONS_DATASET, &segment)?;
        let (prev, batches): (u64, Vec<RecordBatch>) = committed.unwrap_or((0, Vec::new()));
        // The latest committed revision of each logical edge: (revision, edge id, content).
        let mut latest: HashMap<(String, String), (u32, String, Content)> = HashMap::new();
        for batch in &batches {
            visit_relation_rows(batch, |row| {
                let key = (row.source_edge_id.to_owned(), row.relation_kind.to_owned());
                let content = Content {
                    weight_raw: row.weight_raw,
                    weight_scale: row.weight_scale,
                    attrs_sha256: row.attrs_sha256.to_vec(),
                    src_instrument_id: row.src_instrument_id.map(str::to_owned),
                    dst_instrument_id: row.dst_instrument_id.map(str::to_owned),
                    source_relation_kind: row.source_relation_kind.map(str::to_owned),
                };
                if latest.get(&key).is_none_or(|held| row.revision > held.0) {
                    latest.insert(key, (row.revision, row.edge_id.to_owned(), content));
                }
                Ok(())
            })
            .map_err(|e| invalid(format!("{segment}: {e}")))?;
        }
        let mut write = EdgeWrite {
            partition: segment.clone(),
            offered: incoming.len(),
            ..EdgeWrite::default()
        };
        // (edge, revision, edge id, supersedes, attrs digest)
        type Row<'d> = (&'d RelationDraft, u32, String, Option<String>, [u8; 32]);
        let mut rows: Vec<Row<'_>> = Vec::new();
        for edge in incoming {
            let digest: [u8; 32] = Sha256::digest(edge.attrs_json.as_bytes()).into();
            let content = Content {
                weight_raw: edge.weight.map(|w| w.0),
                weight_scale: edge.weight.map(|w| w.1),
                attrs_sha256: digest.to_vec(),
                src_instrument_id: edge.src_instrument_id.clone(),
                dst_instrument_id: edge.dst_instrument_id.clone(),
                source_relation_kind: edge.source_relation_kind.clone(),
            };
            let key = (edge.source_edge_id.clone(), edge.relation_kind.to_owned());
            let (revision, supersedes) = match latest.get(&key) {
                Some((_, _, held)) if *held == content => {
                    write.held += 1;
                    continue;
                }
                Some((revision, prior, _)) => {
                    write.revised += 1;
                    (revision + 1, Some(prior.clone()))
                }
                None => {
                    write.added += 1;
                    (0, None)
                }
            };
            let id = edge_id(edge.source_id, &edge.source_edge_id, revision);
            // A claim offered twice in one run is written once.
            latest.insert(key, (revision, id.clone(), content));
            rows.push((edge, revision, id, supersedes, digest));
        }
        if rows.is_empty() || dry_run {
            out.push(write);
            continue;
        }
        let relation_rows: Vec<RelationRow<'_>> = rows
            .iter()
            .map(|(edge, revision, id, supersedes, digest)| RelationRow {
                edge_id: id,
                source_id: edge.source_id,
                source_edge_id: &edge.source_edge_id,
                relation_kind: edge.relation_kind,
                source_relation_kind: edge.source_relation_kind.as_deref(),
                src_node: &edge.src_node,
                src_instrument_id: edge.src_instrument_id.as_deref(),
                dst_node: &edge.dst_node,
                dst_instrument_id: edge.dst_instrument_id.as_deref(),
                period: &edge.period,
                weight_raw: edge.weight.map(|w| w.0),
                weight_scale: edge.weight.map(|w| w.1),
                occurred_at_ns: None,
                available_at_ns: edge.available_at_ns,
                available_date: edge.available_date,
                availability_policy: edge.availability_policy,
                ingested_at_ns: edge.ingested_at_ns,
                revision: *revision,
                supersedes: supersedes.as_deref(),
                attrs_json: &edge.attrs_json,
                attrs_sha256: digest,
                quality: "HEALTHY",
            })
            .collect();
        let batch =
            relations_batch(&relation_rows).map_err(|e| invalid(format!("{segment}: {e}")))?;
        let mut next = batches;
        next.push(batch);
        validate_relations_batches(&next).map_err(|e| invalid(format!("{segment}: {e}")))?;
        validate_partition(RELATIONS_DATASET, &segment, &next)
            .map_err(|e| invalid(format!("{segment}: {e}")))?;
        let manifest = commit_partition(&CommitRequest {
            root,
            dataset: RELATIONS_DATASET,
            partition: &segment,
            batches: &next,
            schema_version: RELATIONS_V1,
            key_columns: &["edge_id"],
            expected_prev: prev,
            writer_id,
            source_revisions,
            heartbeat_rows: None,
        })
        .map_err(|e| invalid(format!("{segment}: {e}")))?;
        write.generation = manifest.generation();
        out.push(write);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use stock_domain::canonical::{RELATIONS_DATASET, visit_relation_rows};

    use super::{RelationDraft, commit, edge_id};
    use crate::ingest::read_committed;

    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A US first-party edge (exact acceptance) and a KR one (the receipt day).
    fn drafts() -> Vec<RelationDraft> {
        vec![
            RelationDraft {
                source_id: "sec_xbrl_concentration",
                source_edge_id: "0001604778-26-000020:US-000000001:CUSTOMER:2026-03-28:sec:320193"
                    .to_owned(),
                relation_kind: "CUSTOMER",
                source_relation_kind: Some("us-gaap:CustomerConcentrationRiskMember".to_owned()),
                src_node: "sec:1604778".to_owned(),
                src_instrument_id: Some("US-000000001".to_owned()),
                dst_node: "sec:320193".to_owned(),
                dst_instrument_id: Some("US-000000010".to_owned()),
                period: "2026-03-28".to_owned(),
                weight: Some((50, 0)),
                available_at_ns: Some(1_779_309_065_000_000_000),
                available_date: None,
                availability_policy: "EXACT",
                ingested_at_ns: 1_779_309_065_000_000_001,
                attrs_json: "{\"basis\":\"XBRL_CONCENTRATION\"}".to_owned(),
            },
            RelationDraft {
                source_id: "dart_business_table",
                source_edge_id: "20260311000100:SUPPLIER:2025-12-31:anonymous:00126380/A사"
                    .to_owned(),
                relation_kind: "SUPPLIER",
                source_relation_kind: Some("매입처".to_owned()),
                src_node: "dart:00126380".to_owned(),
                src_instrument_id: Some("KR-000000001".to_owned()),
                dst_node: "anonymous:00126380/A사".to_owned(),
                dst_instrument_id: None,
                period: "2025-12-31".to_owned(),
                weight: Some((2157, 2)),
                available_at_ns: None,
                available_date: Some(20_523),
                availability_policy: "NEXT_SESSION",
                ingested_at_ns: 1_773_300_000_000_000_000,
                attrs_json: "{}".to_owned(),
            },
        ]
    }

    /// Both markets' edges commit onto their own source partitions, read back with their ids and
    /// availability; offered again, nothing is written.
    #[test]
    fn edges_commit_once_per_source() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let tmp = TempDir(
            std::env::temp_dir().join(format!("sa-relations-{}-{nanos}", std::process::id())),
        );
        std::fs::create_dir_all(&tmp.0).expect("temp dir");
        let revisions = ["test".to_owned()];
        let first = commit(&tmp.0, &drafts(), "test", &revisions, false).expect("commit");
        assert_eq!(
            first
                .iter()
                .map(|w| (w.partition.as_str(), w.added, w.generation > 0))
                .collect::<Vec<_>>(),
            [
                ("source=dart_business_table/period=2025", 1, true),
                ("source=sec_xbrl_concentration/period=2026", 1, true),
            ]
        );
        let (_, batches) = read_committed(
            &tmp.0,
            RELATIONS_DATASET,
            "source=sec_xbrl_concentration/period=2026",
        )
        .expect("read")
        .expect("committed");
        let mut rows = Vec::new();
        for batch in &batches {
            visit_relation_rows(batch, |row| {
                rows.push((
                    row.edge_id.to_owned(),
                    row.available_at_ns,
                    row.weight_raw,
                    row.revision,
                ));
                Ok(())
            })
            .expect("rows");
        }
        assert_eq!(
            rows,
            [(
                edge_id("sec_xbrl_concentration", &drafts()[0].source_edge_id, 0),
                Some(1_779_309_065_000_000_000),
                Some(50),
                0
            )]
        );
        let again = commit(&tmp.0, &drafts(), "test", &revisions, false).expect("again");
        assert!(again.iter().all(|w| w.held == 1 && w.generation == 0));
    }
}
