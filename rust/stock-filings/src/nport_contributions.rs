//! The producer's half of `nport_contributions.v1` (lead 6e 2026-10-15, decision (ii); the
//! contract: `stock_domain::canonical::NPORT_CONTRIBUTIONS_DATASET`; the reader:
//! `stock_analysis::nport`): from the staged data set ([`crate::sec_nport::load`]) every winning
//! filing's `FILING` row and each (filing, holding ticker)'s `ISSUER` row — the Python
//! aggregate's own SQL per filing instead of per data set, the sums exact
//! (`stock_analysis::nport::exact_sum`).
//!
//! * The tickers are resolved once (every distinct holding ticker of the data set, the US symbol
//!   master) and staged (`tick`), so the `ISSUER` rows stream out of SQLite ordered by
//!   instrument id — a reader of one stock prunes every other row group.
//! * Partition: the filing's quarter, as its edges'; the data set's for an unreadable filing date.
//! * Commit ([`commit_contributions`]): never restated — a row the partition holds with the same
//!   content is held, with other content a conflict (counted, the first kept); a release the
//!   partition's lineage names is not read again.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::RecordBatch;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use stock_analysis::nport::{exact_decimal, exact_sum};
use stock_domain::canonical::{
    NPORT_CONTRIBUTIONS_DATASET, NportContributionRow, nport_contribution_id,
    nport_contributions_batch, validate_nport_contributions_batches, validate_partition,
    visit_nport_contribution_rows,
};
use stock_domain::lake::nport_contributions_segment;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::NPORT_CONTRIBUTIONS_V1;

use crate::sec_nport::{Quarter, SOURCE_ID, Stamps, day_of, quarter_of};

/// The writer recorded on a commit.
pub const WRITER: &str = "stock_filings_sec_nport_contributions";
/// Rows per Arrow batch (≈ a row group: one stock's rows in a quarter sit in one or two).
pub const CHUNK: usize = 65_536;

/// One row, owned until its batch is built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContributionRow {
    /// `FILING` or `ISSUER`.
    pub row_kind: &'static str,
    /// The accession.
    pub accession: String,
    /// Series id, else `cik:<cik>`.
    pub holder_key: String,
    /// The series id.
    pub series_id: Option<String>,
    /// `FILING`: the series name, else the registrant's.
    pub holder_name: Option<String>,
    /// `FILING`: the fund's id.
    pub fund_instrument_id: Option<String>,
    /// `FILING`: net assets, exact.
    pub net_assets: Option<(i64, u8)>,
    /// `Date32` of the report date.
    pub report_date: i32,
    /// `Date32` of the filing date.
    pub filing_date: Option<i32>,
    /// `ISSUER`: the ticker.
    pub ticker: Option<String>,
    /// `ISSUER`: its id.
    pub instrument_id: Option<String>,
    /// Holding rows.
    pub holdings_n: i64,
    /// Shares, exact, and the numbers counted.
    pub shares: (Option<(i64, u8)>, i64),
    /// Dollar value, exact, and the numbers counted.
    pub value: (Option<(i64, u8)>, i64),
}

impl ContributionRow {
    /// Its `contribution_id`.
    pub fn id(&self) -> String {
        nport_contribution_id(&self.accession, self.ticker.as_deref())
    }

    /// The contract row (`id` = [`ContributionRow::id`]).
    pub fn row<'a>(&'a self, id: &'a str, stamps: Stamps) -> NportContributionRow<'a> {
        NportContributionRow {
            contribution_id: id,
            row_kind: self.row_kind,
            source_id: SOURCE_ID,
            accession: &self.accession,
            holder_key: &self.holder_key,
            series_id: self.series_id.as_deref(),
            holder_name: self.holder_name.as_deref(),
            fund_instrument_id: self.fund_instrument_id.as_deref(),
            net_assets_raw: self.net_assets.map(|n| n.0),
            net_assets_scale: self.net_assets.map(|n| n.1),
            report_date: self.report_date,
            filing_date: self.filing_date,
            ticker: self.ticker.as_deref(),
            instrument_id: self.instrument_id.as_deref(),
            holdings_n: self.holdings_n,
            shares_raw: self.shares.0.map(|s| s.0),
            shares_scale: self.shares.0.map(|s| s.1),
            shares_n: self.shares.1,
            value_raw: self.value.0.map(|v| v.0),
            value_scale: self.value.0.map(|v| v.1),
            value_n: self.value.1,
            available_at_ns: stamps.available_at_ns,
            ingested_at_ns: stamps.ingested_at_ns,
        }
    }
}

/// The content the never-restated rule compares (everything but the clocks).
fn content_digest(row: &NportContributionRow<'_>) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut text = |value: Option<&str>| match value {
        Some(text) => {
            hash.update([1]);
            hash.update((text.len() as u64).to_le_bytes());
            hash.update(text.as_bytes());
        }
        None => hash.update([0]),
    };
    for value in [
        Some(row.contribution_id),
        Some(row.row_kind),
        Some(row.source_id),
        Some(row.accession),
        Some(row.holder_key),
        row.series_id,
        row.holder_name,
        row.fund_instrument_id,
        row.ticker,
        row.instrument_id,
    ] {
        text(value);
    }
    for value in [
        Some(i64::from(row.report_date)),
        row.filing_date.map(i64::from),
        Some(row.holdings_n),
        row.net_assets_raw,
        row.net_assets_scale.map(i64::from),
        row.shares_raw,
        row.shares_scale.map(i64::from),
        Some(row.shares_n),
        row.value_raw,
        row.value_scale.map(i64::from),
        Some(row.value_n),
    ] {
        match value {
            Some(n) => {
                hash.update([1]);
                hash.update(n.to_le_bytes());
            }
            None => hash.update([0]),
        }
    }
    hash.finalize().into()
}

/// What [`contributions`] counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContributionReport {
    /// `FILING` rows.
    pub filings: usize,
    /// `ISSUER` rows.
    pub issuers: usize,
    /// `ISSUER` rows whose ticker resolved.
    pub resolved: usize,
    /// Rows placed in the data set's quarter because their filing date did not read.
    pub undated: usize,
}

/// Every distinct holding ticker of the staged data set (to resolve once).
///
/// # Errors
///
/// SQLite.
pub fn holding_tickers(db: &Connection) -> Result<Vec<String>, String> {
    let sql = |e: rusqlite::Error| format!("sqlite: {e}");
    let mut statement = db
        .prepare(
            "SELECT DISTINCT i.ticker FROM hold h JOIN idn i ON i.holding_id = h.holding_id
             WHERE i.ticker IS NOT NULL ORDER BY i.ticker",
        )
        .map_err(sql)?;
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)
}

/// Stages the resolution (`tick`: ticker → instrument id) the `ISSUER` rows are ordered by.
///
/// # Errors
///
/// SQLite.
pub fn stage_resolution(db: &Connection, resolved: &HashMap<String, String>) -> Result<(), String> {
    let sql = |e: rusqlite::Error| format!("sqlite: {e}");
    db.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS tick (ticker TEXT PRIMARY KEY, instrument_id TEXT);
         DELETE FROM tick; BEGIN;",
    )
    .map_err(sql)?;
    {
        let mut insert = db.prepare("INSERT INTO tick VALUES (?, ?)").map_err(sql)?;
        for (ticker, id) in resolved {
            insert.execute([ticker, id]).map_err(sql)?;
        }
    }
    db.execute_batch("COMMIT").map_err(sql)
}

fn date32(iso: &str) -> Option<i32> {
    day_of(iso).map(|day| {
        (day - chrono::NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch")).num_days() as i32
    })
}

/// Streams `quarter`'s rows (module doc) into `each` in chunks of [`CHUNK`]: the `FILING` rows,
/// then the `ISSUER` rows by instrument id (unresolved last). [`stage_resolution`] and
/// `crate::sec_nport::stage_funds` first (the fund table names each filing's fund id).
///
/// # Errors
///
/// SQLite; `each`'s own error.
pub fn contributions(
    db: &Connection,
    quarter: Quarter,
    data_set: Quarter,
    mut each: impl FnMut(Vec<ContributionRow>) -> Result<(), String>,
) -> Result<ContributionReport, String> {
    let sql = |e: rusqlite::Error| format!("sqlite: {e}");
    let mut report = ContributionReport::default();
    let placed = |filed: Option<i32>, iso: &str| -> (bool, bool) {
        let quarter_of_filing = day_of(iso).map(quarter_of);
        (
            quarter_of_filing.unwrap_or(data_set) == quarter,
            filed.is_none(),
        )
    };
    let mut chunk: Vec<ContributionRow> = Vec::with_capacity(CHUNK);
    // FILING rows: every winner with a readable report date, with its holding rows.
    let mut counts: HashMap<String, i64> = HashMap::new();
    {
        let mut statement = db
            .prepare("SELECT accession_number, COUNT(*) FROM hold GROUP BY accession_number")
            .map_err(sql)?;
        let mut rows = statement.query([]).map_err(sql)?;
        while let Some(row) = rows.next().map_err(sql)? {
            counts.insert(row.get(0).map_err(sql)?, row.get(1).map_err(sql)?);
        }
    }
    {
        let mut statement = db
            .prepare(
                "SELECT s.acc, COALESCE(NULLIF(s.series_id,''), 'cik:' || s.cik), s.series_id,
                   s.report_date, s.filing_date,
                   COALESCE(NULLIF(s.series_name,''), NULLIF(s.registrant,'')), f.instrument_id,
                   s.net_assets
                 FROM sub s JOIN win w ON w.acc = s.acc
                 LEFT JOIN fund f ON f.series_id = s.series_id
                 WHERE s.report_date <> '' ORDER BY s.acc",
            )
            .map_err(sql)?;
        let mut rows = statement.query([]).map_err(sql)?;
        while let Some(row) = rows.next().map_err(sql)? {
            let accession: String = row.get(0).map_err(sql)?;
            let filed_iso: String = row.get(4).map_err(sql)?;
            let filing_date = date32(&filed_iso);
            let (mine, undated) = placed(filing_date, &filed_iso);
            if !mine {
                continue;
            }
            let Some(report_date) = date32(&row.get::<_, String>(3).map_err(sql)?) else {
                continue;
            };
            let series: String = row.get(2).map_err(sql)?;
            let net_assets: String = row.get(7).map_err(sql)?;
            report.filings += 1;
            report.undated += usize::from(undated);
            chunk.push(ContributionRow {
                row_kind: "FILING",
                holder_name: row.get(5).map_err(sql)?,
                fund_instrument_id: row.get(6).map_err(sql)?,
                net_assets: exact_decimal(&net_assets),
                holdings_n: counts.get(&accession).copied().unwrap_or(0),
                accession,
                holder_key: row.get(1).map_err(sql)?,
                series_id: (!series.is_empty()).then_some(series),
                report_date,
                filing_date,
                ticker: None,
                instrument_id: None,
                shares: (None, 0),
                value: (None, 0),
            });
            if chunk.len() >= CHUNK {
                each(std::mem::replace(&mut chunk, Vec::with_capacity(CHUNK)))?;
            }
        }
    }
    drop(counts);
    // ISSUER rows: the Python aggregate's SQL per (filing, ticker), ordered by instrument id.
    let mut statement = db
        .prepare(
            "SELECT s.acc, COALESCE(NULLIF(s.series_id,''), 'cik:' || s.cik), s.series_id,
               s.report_date, s.filing_date, i.ticker, t.instrument_id, COUNT(*),
               GROUP_CONCAT(CASE WHEN UPPER(h.unit) = 'NS' THEN h.balance END, '|'),
               GROUP_CONCAT(h.currency_value, '|')
             FROM hold h JOIN sub s ON s.acc = h.accession_number
             JOIN idn i ON i.holding_id = h.holding_id
             LEFT JOIN tick t ON t.ticker = i.ticker
             WHERE i.ticker IS NOT NULL AND s.report_date <> ''
             GROUP BY s.acc, i.ticker
             ORDER BY t.instrument_id IS NULL, t.instrument_id, i.ticker, s.acc",
        )
        .map_err(sql)?;
    let mut rows = statement.query([]).map_err(sql)?;
    while let Some(row) = rows.next().map_err(sql)? {
        let filed_iso: String = row.get(4).map_err(sql)?;
        let filing_date = date32(&filed_iso);
        let (mine, undated) = placed(filing_date, &filed_iso);
        if !mine {
            continue;
        }
        let Some(report_date) = date32(&row.get::<_, String>(3).map_err(sql)?) else {
            continue;
        };
        let series: String = row.get(2).map_err(sql)?;
        let instrument_id: Option<String> = row.get(6).map_err(sql)?;
        let balances: Option<String> = row.get(8).map_err(sql)?;
        let values: Option<String> = row.get(9).map_err(sql)?;
        report.issuers += 1;
        report.resolved += usize::from(instrument_id.is_some());
        report.undated += usize::from(undated);
        chunk.push(ContributionRow {
            row_kind: "ISSUER",
            holder_name: None,
            fund_instrument_id: None,
            net_assets: None,
            accession: row.get(0).map_err(sql)?,
            holder_key: row.get(1).map_err(sql)?,
            series_id: (!series.is_empty()).then_some(series),
            report_date,
            filing_date,
            ticker: Some(row.get(5).map_err(sql)?),
            instrument_id,
            holdings_n: row.get(7).map_err(sql)?,
            shares: exact_sum(balances.as_deref()),
            value: exact_sum(values.as_deref()),
        });
        if chunk.len() >= CHUNK {
            each(std::mem::replace(&mut chunk, Vec::with_capacity(CHUNK)))?;
        }
    }
    if !chunk.is_empty() {
        each(chunk)?;
    }
    Ok(report)
}

/// What [`commit_contributions`] did to one partition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContributionWrite {
    /// The partition below `nport_contributions/`.
    pub partition: String,
    /// Rows offered.
    pub offered: usize,
    /// Rows written.
    pub added: usize,
    /// Rows the partition held unchanged.
    pub held: usize,
    /// Rows the partition held with other content (the first kept).
    pub conflicts: usize,
    /// The partition's lineage already named this release.
    pub known_release: bool,
    /// The committed generation.
    pub generation: Option<u64>,
}

/// One filing quarter's rows onto its partition of the canonical lake `root` (module doc);
/// `produce` hands every row of the quarter to the sink it is given.
///
/// # Errors
///
/// A partition that cannot be read, a row the contract refuses, a refused commit; `produce`'s
/// own error.
pub fn commit_contributions(
    root: &Path,
    quarter: Quarter,
    revision: &str,
    stamps: Stamps,
    dry_run: bool,
    produce: impl FnOnce(
        &mut dyn FnMut(Vec<ContributionRow>) -> Result<(), String>,
    ) -> Result<(), String>,
) -> Result<ContributionWrite, String> {
    let segment =
        nport_contributions_segment(SOURCE_ID, quarter.0, quarter.1).map_err(|e| e.to_string())?;
    let mut write = ContributionWrite {
        partition: segment.clone(),
        ..ContributionWrite::default()
    };
    let dir = layout::partition_dir(root, NPORT_CONTRIBUTIONS_DATASET, &segment)
        .map_err(|e| e.to_string())?;
    let current = layout::read_current(&dir).map_err(|e| e.to_string())?;
    let mut lineage: Vec<String> = vec![revision.to_string()];
    if let Some(generation) = current {
        let manifest = read_manifest_at(root, NPORT_CONTRIBUTIONS_DATASET, &segment, generation)
            .map_err(|e| format!("{segment}: {e}"))?;
        if manifest.source_revisions().iter().any(|r| r == revision) {
            write.known_release = true;
            produce(&mut |chunk: Vec<ContributionRow>| {
                write.offered += chunk.len();
                write.held += chunk.len();
                Ok(())
            })?;
            return Ok(write);
        }
        lineage.extend(manifest.source_revisions().iter().cloned());
    }
    lineage.sort();
    lineage.dedup();
    let (prev, mut batches): (u64, Vec<RecordBatch>) = match current {
        None => (0, Vec::new()),
        Some(_) => {
            let outcome =
                read_partition(root, NPORT_CONTRIBUTIONS_DATASET, &segment, Verify::Sha256)
                    .map_err(|e| format!("{segment}: {e}"))?;
            if let Some(q) = outcome.quarantined.first() {
                return Err(format!(
                    "{segment}: generation {} has a file that did not verify ({}: {})",
                    outcome.generation, q.path, q.reason
                ));
            }
            (outcome.generation, outcome.batches)
        }
    };
    let mut held: HashMap<String, [u8; 32]> = HashMap::new();
    for batch in &batches {
        visit_nport_contribution_rows(batch, |row| {
            held.insert(row.contribution_id.to_string(), content_digest(row));
            Ok(())
        })
        .map_err(|e| format!("{segment}: {e}"))?;
    }
    let carried = batches.len();
    let mut sink = |chunk: Vec<ContributionRow>| -> Result<(), String> {
        write.offered += chunk.len();
        let ids: Vec<String> = chunk.iter().map(ContributionRow::id).collect();
        let mut rows: Vec<NportContributionRow<'_>> = Vec::with_capacity(chunk.len());
        for (one, id) in chunk.iter().zip(&ids) {
            let row = one.row(id, stamps);
            let digest = content_digest(&row);
            match held.get(id) {
                Some(first) if *first == digest => write.held += 1,
                Some(_) => write.conflicts += 1,
                None => {
                    held.insert(id.clone(), digest);
                    rows.push(row);
                }
            }
        }
        write.added += rows.len();
        if rows.is_empty() || dry_run {
            return Ok(());
        }
        batches.push(nport_contributions_batch(&rows).map_err(|e| format!("{segment}: {e}"))?);
        Ok(())
    };
    produce(&mut sink)?;
    if dry_run || batches.len() == carried {
        return Ok(write);
    }
    validate_nport_contributions_batches(&batches).map_err(|e| format!("{segment}: {e}"))?;
    validate_partition(NPORT_CONTRIBUTIONS_DATASET, &segment, &batches)
        .map_err(|e| format!("{segment}: {e}"))?;
    let manifest = commit_partition(&CommitRequest {
        root,
        dataset: NPORT_CONTRIBUTIONS_DATASET,
        partition: &segment,
        batches: &batches,
        schema_version: NPORT_CONTRIBUTIONS_V1,
        key_columns: &["contribution_id"],
        expected_prev: prev,
        writer_id: WRITER,
        source_revisions: &lineage,
        heartbeat_rows: Some(CHUNK),
    })
    .map_err(|e| format!("{segment}: {e}"))?;
    write.generation = Some(manifest.generation());
    Ok(write)
}

/// The filing quarters the staged winners fall in (the data set's for an unreadable filing date).
///
/// # Errors
///
/// SQLite.
pub fn contribution_quarters(
    db: &Connection,
    data_set: Quarter,
) -> Result<BTreeMap<Quarter, usize>, String> {
    let sql = |e: rusqlite::Error| format!("sqlite: {e}");
    let mut statement = db
        .prepare(
            "SELECT s.filing_date, COUNT(*) FROM sub s JOIN win w ON w.acc = s.acc
             WHERE s.report_date <> '' GROUP BY s.filing_date",
        )
        .map_err(sql)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(sql)?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (filed, count) = row.map_err(sql)?;
        let quarter = day_of(&filed).map_or(data_set, quarter_of);
        *out.entry(quarter).or_insert(0) += count as usize;
    }
    Ok(out)
}
