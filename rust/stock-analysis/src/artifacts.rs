//! Immutable captured research and decision-packet documents. Original bytes are kept;
//! neither a source cutoff nor a claimed generated_at is treated as archive availability.
use std::collections::BTreeMap;
use std::path::Path;

use arrow::array::{Int64Array, RecordBatch, StringArray};
use serde_json::Value;
use stock_lake::analysis_schema::{
    ANALYSIS_ARTIFACTS_DATASET, ANALYSIS_ARTIFACTS_V1, analysis_artifacts_schema_v1,
};

use crate::deep::{bucket_of, check_market};
use crate::docstore::{self, AppendOutcome, DocRow, DocSpec};
use crate::error::{Result, invalid};
use crate::table::{Cell, Table, column};

/// One commit key per instrument, document kind and exact payload hash.
pub const SPEC: DocSpec = DocSpec {
    dataset: ANALYSIS_ARTIFACTS_DATASET,
    version: ANALYSIS_ARTIFACTS_V1,
    key_columns: &["instrument_id", "kind", "document_sha256"],
};

/// The byte-preserving row and its actual archival clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactRow {
    /// Venue ticker, not an execution instrument ID.
    pub instrument_id: String,
    /// KR or US.
    pub market: String,
    /// COMPANY_RESEARCH or COMPANY_DECISION_PACKET.
    pub kind: String,
    /// SHA-256 of document UTF-8, including original whitespace.
    pub document_sha256: String,
    /// Immutable source analysis identifier.
    pub source_analysis_id: String,
    /// Original producer revision.
    pub source_revision: String,
    /// Source's own cutoff; not proof of historical archive availability.
    pub source_pit_cutoff: String,
    /// GENERATED_BEFORE_PUBLICATION or LATEST_BEFORE_REPLACEMENT.
    pub capture_mode: String,
    /// Original document, unchanged.
    pub document: String,
    /// Capturing producer.
    pub writer: String,
    /// First archiver capture clock, UTC ns, sampled before commit IO.
    /// This is not a commit-visibility or successful-publication receipt.
    pub archived_at_ns: i64,
}

impl DocRow for ArtifactRow {
    fn key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.instrument_id, self.kind, self.document_sha256
        )
    }
    fn order(&self) -> (String, i64) {
        (self.instrument_id.clone(), self.archived_at_ns)
    }
    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(analysis_artifacts_schema_v1());
        let mut output = Vec::with_capacity(rows.len());
        for row in rows {
            let mut cells = table.row();
            for (key, text) in [
                ("instrument_id", &row.instrument_id),
                ("market", &row.market),
                ("kind", &row.kind),
                ("document_sha256", &row.document_sha256),
                ("source_analysis_id", &row.source_analysis_id),
                ("source_revision", &row.source_revision),
                ("source_pit_cutoff", &row.source_pit_cutoff),
                ("capture_mode", &row.capture_mode),
                ("document", &row.document),
                ("writer", &row.writer),
            ] {
                table.set(&mut cells, key, Cell::Str(text.clone()))?;
            }
            table.set(&mut cells, "archived_at_ns", Cell::I64(row.archived_at_ns))?;
            output.push(cells);
        }
        table.batch(&output)
    }
    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |key| column::<StringArray>(batch, key);
        let ids = s("instrument_id")?;
        let markets = s("market")?;
        let kinds = s("kind")?;
        let hashes = s("document_sha256")?;
        let aids = s("source_analysis_id")?;
        let revisions = s("source_revision")?;
        let cutoffs = s("source_pit_cutoff")?;
        let modes = s("capture_mode")?;
        let documents = s("document")?;
        let writers = s("writer")?;
        let clocks = column::<Int64Array>(batch, "archived_at_ns")?;
        let mut rows = Vec::with_capacity(batch.num_rows());
        for i in 0..batch.num_rows() {
            let row = Self {
                instrument_id: ids.value(i).into(),
                market: markets.value(i).into(),
                kind: kinds.value(i).into(),
                document_sha256: hashes.value(i).into(),
                source_analysis_id: aids.value(i).into(),
                source_revision: revisions.value(i).into(),
                source_pit_cutoff: cutoffs.value(i).into(),
                capture_mode: modes.value(i).into(),
                document: documents.value(i).into(),
                writer: writers.value(i).into(),
                archived_at_ns: clocks.value(i),
            };
            let rebuilt = artifact_row(
                row.document.clone(),
                &row.market,
                &row.instrument_id,
                &row.kind,
                &row.capture_mode,
                &row.writer,
                row.archived_at_ns,
            )?;
            if row != rebuilt {
                return Err(invalid(
                    "artifact columns differ from the original document",
                ));
            }
            rows.push(row);
        }
        Ok(rows)
    }
}

fn required<'a>(doc: &'a Value, key: &str) -> Result<&'a str> {
    doc[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid(format!("artifact requires {key}")))
}

fn instant(text: &str) -> Result<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|time| time.timestamp_nanos_opt())
        .ok_or_else(|| invalid("artifact source cutoff is not an aware instant"))
}

fn check_symbol(symbol: &str) -> Result<()> {
    if symbol.is_empty()
        || symbol.starts_with('.')
        || symbol.len() > 32
        || !symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(invalid("invalid artifact symbol"));
    }
    Ok(())
}

/// Parse all required source pins without interpreting or correcting its research content.
pub fn artifact_row(
    document: String,
    market: &str,
    symbol: &str,
    kind: &str,
    mode: &str,
    writer: &str,
    now_ns: i64,
) -> Result<ArtifactRow> {
    check_market(market)?;
    check_symbol(symbol)?;
    if !["GENERATED_BEFORE_PUBLICATION", "LATEST_BEFORE_REPLACEMENT"].contains(&mode)
        || writer.is_empty()
        || writer.contains(['/', '\\'])
    {
        return Err(invalid("invalid artifact capture provenance"));
    }
    let doc: Value =
        serde_json::from_str(&document).map_err(|e| invalid(format!("artifact JSON: {e}")))?;
    let (id, revision, cutoff) = match kind {
        "COMPANY_RESEARCH" => {
            if doc["schema_version"] != "company_research_advice.v1"
                || doc["market"] != market
                || doc["symbol"] != symbol
                || doc["execution_authority"] != "RESEARCH_ONLY"
                || doc["eligible_for_live"] != false
                || doc["order_calls"].as_u64() != Some(0)
            {
                return Err(invalid(
                    "artifact research identity/schema/authority mismatch",
                ));
            }
            (
                required(&doc, "source_analysis_id")?,
                required(&doc, "source_analysis_revision")?,
                required(&doc, "source_pit_cutoff")?,
            )
        }
        "COMPANY_DECISION_PACKET" => {
            if doc["schema_version"] != "company_decision_packet.v1"
                || doc["subject"]["market"] != market
                || doc["subject"]["symbol"] != symbol
                || doc["authority"]["mode"] != "RESEARCH_AND_ADVISORY_ONLY_NOT_EXECUTION"
                || [
                    "may_place_order",
                    "may_create_scenario",
                    "may_override_risk_gate",
                    "cross_horizon_total_score",
                ]
                .iter()
                .any(|key| doc["authority"][key] != false)
            {
                return Err(invalid(
                    "artifact packet identity/schema/authority mismatch",
                ));
            }
            let lineage = &doc["analysis_lineage"];
            (
                required(lineage, "analysis_id")?,
                required(lineage, "revision")?,
                required(lineage, "pit_cutoff")?,
            )
        }
        _ => return Err(invalid("unsupported artifact kind")),
    };
    if instant(cutoff)? > now_ns {
        return Err(invalid("artifact source cutoff is after archive clock"));
    }
    Ok(ArtifactRow {
        instrument_id: symbol.into(),
        market: market.into(),
        kind: kind.into(),
        document_sha256: docstore::sha256_hex(document.as_bytes()),
        source_analysis_id: id.into(),
        source_revision: revision.into(),
        source_pit_cutoff: cutoff.into(),
        capture_mode: mode.into(),
        document,
        writer: writer.into(),
        archived_at_ns: now_ns,
    })
}

/// Separate source-cutoff cohorts; capture-clock queries always use archived_at_ns.
pub fn partition(row: &ArtifactRow) -> Result<String> {
    let time = chrono::DateTime::from_timestamp_nanos(instant(&row.source_pit_cutoff)?);
    Ok(format!(
        "market={}/month={}/bucket={:02}",
        row.market,
        time.format("%Y-%m"),
        bucket_of(&row.instrument_id)
    ))
}

/// Archive first. An exact retry preserves its original first-capture clock and bytes.
pub fn put(lake: &Path, rows: Vec<ArtifactRow>, now_ns: i64) -> Result<Vec<AppendOutcome>> {
    let mut groups: BTreeMap<String, Vec<ArtifactRow>> = BTreeMap::new();
    for row in rows {
        let rebuilt = artifact_row(
            row.document.clone(),
            &row.market,
            &row.instrument_id,
            &row.kind,
            &row.capture_mode,
            &row.writer,
            row.archived_at_ns,
        )?;
        if row != rebuilt || row.archived_at_ns != now_ns {
            return Err(invalid("artifact write clock/columns mismatch"));
        }
        groups.entry(partition(&row)?).or_default().push(row);
    }
    let mut out = Vec::new();
    for (partition, rows) in groups {
        out.push(docstore::append(lake, &SPEC, &partition, rows, now_ns)?);
    }
    Ok(out)
}

/// Original captured bytes, oldest first. Cutoff filters the archiver capture clock,
/// not the visibility time of a lake commit or the cache publication.
pub fn history(
    lake: &Path,
    market: &str,
    symbol: &str,
    kind: Option<&str>,
    as_of_ns: Option<i64>,
) -> Result<Vec<ArtifactRow>> {
    check_market(market)?;
    check_symbol(symbol)?;
    if as_of_ns.is_some_and(|cutoff| cutoff < 0) {
        return Err(invalid("negative artifact availability cutoff"));
    }
    if kind.is_some_and(|kind| !["COMPANY_RESEARCH", "COMPANY_DECISION_PACKET"].contains(&kind)) {
        return Err(invalid("unsupported artifact history kind"));
    }
    let prefix = format!("market={market}");
    let root = stock_lake::layout::partition_dir(lake, SPEC.dataset, &prefix)?;
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type()?.is_dir() || !name.starts_with("month=") {
            continue;
        }
        let expected_partition = format!("{prefix}/{name}/bucket={:02}", bucket_of(symbol));
        let (_, rows) = docstore::read::<ArtifactRow>(lake, &SPEC, &expected_partition)?;
        for row in &rows {
            if partition(row)? != expected_partition {
                return Err(invalid(
                    "artifact source identity differs from its partition",
                ));
            }
        }
        out.extend(rows.into_iter().filter(|r| {
            r.instrument_id == symbol
                && kind.is_none_or(|kind| r.kind == kind)
                && as_of_ns.is_none_or(|cutoff| r.archived_at_ns <= cutoff)
        }));
    }
    out.sort_by(|a, b| {
        (a.archived_at_ns, &a.document_sha256).cmp(&(b.archived_at_ns, &b.document_sha256))
    });
    Ok(out)
}
