//! Company reports in the lake (`company_report.v1`, `plan/impl/COMPANY-REPORT.md` §5): the store
//! the report worker writes and the desk reads — the `analysis_deep` docstore pattern (symbol
//! buckets, append-only, one commit per bucket that gains a row).
//!
//! A report's `report_id` is the sha256 of its JSON with `report_id` empty ([`seal`]), so a stored
//! document still verifies its own id. An instrument's latest report is its row with the latest
//! `as_of`, ties to the later `created_at`; the report of one bundle is found by `bundle_id`,
//! model and prompt revision (the worker's reuse rule).

use std::path::Path;

use arrow::array::{Int64Array, RecordBatch, StringArray};
use sha2::{Digest, Sha256};
use stock_lake::analysis_schema::{
    COMPANY_REPORT_DATASET, COMPANY_REPORT_V1, company_report_schema_v1,
};

use super::contract::{REPORT_SCHEMA, Report};
use crate::deep::{bucket_of, check_market, deep_partition};
use crate::docstore::{self, AppendOutcome, DocRow, DocSpec};
use crate::error::{Result, invalid};
use crate::table::{Cell, Table, column};

/// The dataset as the append path sees it.
pub const REPORT_SPEC: DocSpec = DocSpec {
    dataset: COMPANY_REPORT_DATASET,
    version: COMPANY_REPORT_V1,
    key_columns: &["instrument_id", "report_id"],
};

/// One stored report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportRow {
    /// Ticker.
    pub instrument_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// The report's content address.
    pub report_id: String,
    /// The bundle it was written from.
    pub bundle_id: String,
    /// The bundle's `as_of`, verbatim.
    pub as_of: String,
    /// The same instant, UTC ns.
    pub as_of_ns: i64,
    /// The model that wrote it.
    pub model: String,
    /// The prompt's revision.
    pub prompt_revision: String,
    /// The checker's revision.
    pub checker_revision: String,
    /// `PASS` | `PARTIAL`.
    pub check_status: String,
    /// When it was stored, UTC ns.
    pub created_at_ns: i64,
    /// sha256 of the document bytes.
    pub document_sha256: String,
    /// Size of the document bytes.
    pub document_bytes: i64,
    /// The document text.
    pub document: String,
}

impl ReportRow {
    fn newer_than(&self, other: &ReportRow) -> bool {
        (self.as_of_ns, self.created_at_ns) > (other.as_of_ns, other.created_at_ns)
    }

    /// The stored report.
    pub fn report(&self) -> std::result::Result<Report, String> {
        serde_json::from_str(&self.document).map_err(|e| format!("company_report.v1 아님 — {e}"))
    }
}

impl DocRow for ReportRow {
    fn key(&self) -> String {
        format!("{}\u{1f}{}", self.instrument_id, self.report_id)
    }

    fn digest(&self) -> Option<&str> {
        Some(&self.document_sha256)
    }

    fn order(&self) -> (String, i64) {
        (self.instrument_id.clone(), self.as_of_ns)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(company_report_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
            table.set(&mut c, "market", s(&r.market))?;
            table.set(&mut c, "report_id", s(&r.report_id))?;
            table.set(&mut c, "bundle_id", s(&r.bundle_id))?;
            table.set(&mut c, "as_of", s(&r.as_of))?;
            table.set(&mut c, "as_of_ns", Cell::I64(r.as_of_ns))?;
            table.set(&mut c, "model", s(&r.model))?;
            table.set(&mut c, "prompt_revision", s(&r.prompt_revision))?;
            table.set(&mut c, "checker_revision", s(&r.checker_revision))?;
            table.set(&mut c, "check_status", s(&r.check_status))?;
            table.set(&mut c, "created_at_ns", Cell::I64(r.created_at_ns))?;
            table.set(&mut c, "document_sha256", s(&r.document_sha256))?;
            table.set(&mut c, "document_bytes", Cell::I64(r.document_bytes))?;
            table.set(&mut c, "document", s(&r.document))?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let i = |name: &str| column::<Int64Array>(batch, name);
        let (ids, markets, reports, bundles, as_ofs) = (
            s("instrument_id")?,
            s("market")?,
            s("report_id")?,
            s("bundle_id")?,
            s("as_of")?,
        );
        let (models, prompts, checkers, statuses) = (
            s("model")?,
            s("prompt_revision")?,
            s("checker_revision")?,
            s("check_status")?,
        );
        let (shas, docs) = (s("document_sha256")?, s("document")?);
        let (as_of_ns, created, bytes) =
            (i("as_of_ns")?, i("created_at_ns")?, i("document_bytes")?);
        Ok((0..batch.num_rows())
            .map(|k| ReportRow {
                instrument_id: ids.value(k).to_string(),
                market: markets.value(k).to_string(),
                report_id: reports.value(k).to_string(),
                bundle_id: bundles.value(k).to_string(),
                as_of: as_ofs.value(k).to_string(),
                as_of_ns: as_of_ns.value(k),
                model: models.value(k).to_string(),
                prompt_revision: prompts.value(k).to_string(),
                checker_revision: checkers.value(k).to_string(),
                check_status: statuses.value(k).to_string(),
                created_at_ns: created.value(k),
                document_sha256: shas.value(k).to_string(),
                document_bytes: bytes.value(k),
                document: docs.value(k).to_string(),
            })
            .collect())
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn instant_ns(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|t| t.timestamp_nanos_opt())
}

/// `report` with its `report_id` set to the sha256 of its JSON with the id empty.
pub fn seal(mut report: Report) -> Report {
    report.report_id = String::new();
    let text = serde_json::to_string(&report).unwrap_or_default();
    report.report_id = sha256_hex(text.as_bytes());
    report
}

/// The row of a sealed report, or why it is refused.
pub fn report_row(report: &Report) -> std::result::Result<ReportRow, String> {
    if report.schema != REPORT_SCHEMA {
        return Err(format!("schema {:?} ≠ {REPORT_SCHEMA}", report.schema));
    }
    if seal(report.clone()).report_id != report.report_id {
        return Err("report_id 가 문서 내용과 맞지 않음".to_owned());
    }
    let as_of_ns = instant_ns(&report.as_of).ok_or("as_of 가 RFC 3339 시각이 아님")?;
    let created_at_ns =
        instant_ns(&report.created_at).ok_or("created_at 이 RFC 3339 시각이 아님")?;
    let document = serde_json::to_string(report).map_err(|e| e.to_string())?;
    Ok(ReportRow {
        instrument_id: report.symbol.clone(),
        market: report.market.clone(),
        report_id: report.report_id.clone(),
        bundle_id: report.bundle_id.clone(),
        as_of: report.as_of.clone(),
        as_of_ns,
        model: report.model.clone(),
        prompt_revision: report.prompt_revision.clone(),
        checker_revision: report.checker_revision.clone(),
        check_status: report.check.status.clone(),
        created_at_ns,
        document_sha256: sha256_hex(document.as_bytes()),
        document_bytes: i64::try_from(document.len()).unwrap_or(i64::MAX),
        document,
    })
}

/// Stores one sealed report in its bucket.
pub fn put(lake: &Path, report: &Report, now_ns: i64) -> Result<AppendOutcome> {
    check_market(&report.market)?;
    let row = report_row(report).map_err(invalid)?;
    docstore::append(
        lake,
        &REPORT_SPEC,
        &deep_partition(&report.market, bucket_of(&row.instrument_id)),
        vec![row],
        now_ns,
    )
}

/// Every stored report of `symbol`.
pub fn rows_of(lake: &Path, market: &str, symbol: &str) -> Result<Vec<ReportRow>> {
    check_market(market)?;
    let (_, rows) = docstore::read::<ReportRow>(
        lake,
        &REPORT_SPEC,
        &deep_partition(market, bucket_of(symbol)),
    )?;
    Ok(rows
        .into_iter()
        .filter(|row| row.instrument_id.eq_ignore_ascii_case(symbol))
        .collect())
}

/// The latest report of `symbol`, or with `report_id` that report.
pub fn get(
    lake: &Path,
    market: &str,
    symbol: &str,
    report_id: Option<&str>,
) -> Result<Option<ReportRow>> {
    let mut best: Option<ReportRow> = None;
    for row in rows_of(lake, market, symbol)? {
        if report_id.is_some_and(|id| id != row.report_id) {
            continue;
        }
        if best.as_ref().is_none_or(|b| row.newer_than(b)) {
            best = Some(row);
        }
    }
    Ok(best)
}

/// The report written from `bundle_id` by `model` under `prompt_revision` (the reuse rule).
pub fn of_bundle(
    lake: &Path,
    market: &str,
    symbol: &str,
    bundle_id: &str,
    model: &str,
    prompt_revision: &str,
) -> Result<Option<ReportRow>> {
    Ok(rows_of(lake, market, symbol)?.into_iter().find(|row| {
        row.bundle_id == bundle_id && row.model == model && row.prompt_revision == prompt_revision
    }))
}
