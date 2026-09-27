//! The input rows of the analysis lake: the collector's SQLite staging file and their Arrow
//! form (`instrument_reference.v1`, `fundamental_periods.v1`).
//!
//! The staging file (`<data>/state/analysis_universe/<M>.sqlite`) is the collector's working
//! state — what it gathered and normalized on its last run (tables `reference_rows`,
//! `period_rows`, written by `stockbot/analysis/universe_inputs.py`). It is not a store of
//! record: [`crate::ingest`] turns it into lake generations, which are.

use std::path::Path;

use arrow::array::{
    Date32Array, Float64Array, Int32Array, Int64Array, ListArray, RecordBatch, StringArray,
    UInt32Array,
};
use rusqlite::{Connection, OpenFlags};
use stock_lake::analysis_schema::{
    PERIOD_NUMBER_COLUMNS, REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS,
    fundamental_periods_schema_v1, instrument_reference_schema_v1,
};

use crate::error::{Result, invalid};
use crate::table::{
    Cell, Table, column, opt_date, opt_f64, opt_i32, opt_i64, opt_str, str_list, u32_at,
};
use crate::time::parse_date;

/// One `instrument_reference.v1` row.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceRow {
    /// Raw venue ticker (`005930`, `AAPL`).
    pub instrument_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// The date the source states its values for.
    pub as_of_date: i32,
    /// Source id (`kis_sector_master`, `krx_openapi_daily`, …).
    pub source_id: String,
    /// Digest-bearing identity of the source's values.
    pub source_revision: String,
    /// [`REFERENCE_TEXT_COLUMNS`], in order.
    pub texts: Vec<Option<String>>,
    /// [`REFERENCE_NUMBER_COLUMNS`], in order.
    pub numbers: Vec<Option<f64>>,
    /// When the source published / was received, when known.
    pub available_at_ns: Option<i64>,
    /// When this system took the row.
    pub ingested_at_ns: i64,
    /// `HEALTHY` | `DEGRADED`.
    pub quality: String,
    /// Restatement counter of the key (0 = first).
    pub revision: u32,
}

impl ReferenceRow {
    /// Text column `name`.
    pub fn text(&self, name: &str) -> Option<&str> {
        REFERENCE_TEXT_COLUMNS
            .iter()
            .position(|c| *c == name)
            .and_then(|i| self.texts[i].as_deref())
    }

    /// Number column `name`.
    pub fn number(&self, name: &str) -> Option<f64> {
        REFERENCE_NUMBER_COLUMNS
            .iter()
            .position(|c| *c == name)
            .and_then(|i| self.numbers[i])
    }

    /// The commit key without the revision.
    pub fn key(&self) -> (String, i32, String) {
        (
            self.instrument_id.clone(),
            self.as_of_date,
            self.source_id.clone(),
        )
    }

    /// Same fact (ingest clock and revision aside).
    pub fn same_fact(&self, other: &ReferenceRow) -> bool {
        self.instrument_id == other.instrument_id
            && self.market == other.market
            && self.as_of_date == other.as_of_date
            && self.source_id == other.source_id
            && self.source_revision == other.source_revision
            && self.texts == other.texts
            && self.numbers == other.numbers
            && self.available_at_ns == other.available_at_ns
            && self.quality == other.quality
    }
}

/// One `fundamental_periods.v1` row.
#[derive(Clone, Debug, PartialEq)]
pub struct PeriodRow {
    /// Raw venue ticker.
    pub instrument_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// Period label (`2025FY`, `2026 반기`, `2026Q2`).
    pub period: String,
    /// `ANNUAL` | `QUARTERLY`.
    pub period_type: String,
    /// Fiscal year.
    pub fiscal_year: i32,
    /// Fiscal quarter of a quarterly period.
    pub fiscal_quarter: Option<i32>,
    /// `CONSOLIDATED` | `SEPARATE` | `UNKNOWN`.
    pub statement_scope: String,
    /// ISO currency of the amounts.
    pub currency: String,
    /// Multiplier of the amounts.
    pub unit: i64,
    /// Period basis of the income accounts.
    pub income_basis: Option<String>,
    /// Period basis of the cash-flow accounts.
    pub cash_flow_basis: Option<String>,
    /// Share of the core metrics present.
    pub coverage: f64,
    /// Fields filled by a proxy.
    pub proxy_fields: Vec<String>,
    /// [`PERIOD_NUMBER_COLUMNS`], in order.
    pub numbers: Vec<Option<f64>>,
    /// `opendart_full_financial` | `opendart_multi_account` | `sec_edgar_companyfacts`.
    pub source_id: String,
    /// Filing identity (DART receipt / SEC first-filed provenance).
    pub source_revision: String,
    /// Filing (receipt) date, when stated.
    pub available_date: Option<i32>,
    /// When this system took the row.
    pub ingested_at_ns: i64,
    /// `HEALTHY` | `DEGRADED`.
    pub quality: String,
    /// Restatement counter of the key (0 = first).
    pub revision: u32,
}

impl PeriodRow {
    /// Number column `name`.
    pub fn number(&self, name: &str) -> Option<f64> {
        PERIOD_NUMBER_COLUMNS
            .iter()
            .position(|c| *c == name)
            .and_then(|i| self.numbers[i])
    }

    /// The commit key without the revision.
    pub fn key(&self) -> (String, String, String) {
        (
            self.instrument_id.clone(),
            self.period.clone(),
            self.source_revision.clone(),
        )
    }

    /// Same fact (ingest clock and revision aside).
    pub fn same_fact(&self, other: &PeriodRow) -> bool {
        let mut a = self.clone();
        a.ingested_at_ns = other.ingested_at_ns;
        a.revision = other.revision;
        a == *other
    }
}

// ── SQLite staging ──────────────────────────────────────────────────────────

fn opt_day(text: Option<String>, what: &str) -> Result<Option<i32>> {
    text.filter(|t| !t.is_empty())
        .map(|t| parse_date(&t).map_err(|e| invalid(format!("{what}: {e}"))))
        .transpose()
}

/// Every staged row of `market` (read-only open; the collector owns the file).
pub fn read_staging(path: &Path, market: &str) -> Result<(Vec<ReferenceRow>, Vec<PeriodRow>)> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut references = Vec::new();
    {
        let select = format!(
            "SELECT instrument_id, as_of_date, source_id, source_revision, {}, {}, \
             available_at_ns, ingested_at_ns, quality FROM reference_rows WHERE market = ?1 \
             ORDER BY instrument_id, as_of_date, source_id",
            REFERENCE_TEXT_COLUMNS.join(", "),
            REFERENCE_NUMBER_COLUMNS.join(", ")
        );
        let mut stmt = conn.prepare(&select)?;
        let mut rows = stmt.query([market])?;
        let texts = REFERENCE_TEXT_COLUMNS.len();
        let numbers = REFERENCE_NUMBER_COLUMNS.len();
        while let Some(row) = rows.next()? {
            let instrument_id: String = row.get(0)?;
            let as_of: String = row.get(1)?;
            let mut t = Vec::with_capacity(texts);
            for i in 0..texts {
                t.push(row.get::<_, Option<String>>(4 + i)?);
            }
            let mut n = Vec::with_capacity(numbers);
            for i in 0..numbers {
                n.push(
                    row.get::<_, Option<f64>>(4 + texts + i)?
                        .filter(|v| v.is_finite()),
                );
            }
            references.push(ReferenceRow {
                as_of_date: parse_date(&as_of)
                    .map_err(|e| invalid(format!("reference_rows {instrument_id}: {e}")))?,
                instrument_id,
                market: market.to_string(),
                source_id: row.get(2)?,
                source_revision: row.get(3)?,
                texts: t,
                numbers: n,
                available_at_ns: row.get(4 + texts + numbers)?,
                ingested_at_ns: row.get(5 + texts + numbers)?,
                quality: row.get(6 + texts + numbers)?,
                revision: 0,
            });
        }
    }
    let mut periods = Vec::new();
    {
        let select = format!(
            "SELECT instrument_id, period, period_type, fiscal_year, fiscal_quarter, \
             statement_scope, currency, unit, income_basis, cash_flow_basis, coverage, \
             proxy_fields, {}, source_id, source_revision, available_date, ingested_at_ns, \
             quality FROM period_rows WHERE market = ?1 ORDER BY instrument_id, period, \
             source_revision",
            PERIOD_NUMBER_COLUMNS.join(", ")
        );
        let mut stmt = conn.prepare(&select)?;
        let mut rows = stmt.query([market])?;
        let numbers = PERIOD_NUMBER_COLUMNS.len();
        while let Some(row) = rows.next()? {
            let instrument_id: String = row.get(0)?;
            let mut n = Vec::with_capacity(numbers);
            for i in 0..numbers {
                n.push(row.get::<_, Option<f64>>(12 + i)?.filter(|v| v.is_finite()));
            }
            let proxies: Option<String> = row.get(11)?;
            let available: Option<String> = row.get(14 + numbers)?;
            periods.push(PeriodRow {
                market: market.to_string(),
                period: row.get(1)?,
                period_type: row.get(2)?,
                fiscal_year: row.get(3)?,
                fiscal_quarter: row.get(4)?,
                statement_scope: row.get(5)?,
                currency: row.get(6)?,
                unit: row.get(7)?,
                income_basis: row.get(8)?,
                cash_flow_basis: row.get(9)?,
                coverage: row.get(10)?,
                proxy_fields: proxies
                    .unwrap_or_default()
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect(),
                numbers: n,
                source_id: row.get(12 + numbers)?,
                source_revision: row.get(13 + numbers)?,
                available_date: opt_day(available, &format!("period_rows {instrument_id}"))?,
                ingested_at_ns: row.get(15 + numbers)?,
                quality: row.get(16 + numbers)?,
                revision: 0,
                instrument_id,
            });
        }
    }
    Ok((references, periods))
}

// ── Arrow ───────────────────────────────────────────────────────────────────

/// `instrument_reference.v1` batch of `rows`.
pub fn reference_batch(rows: &[ReferenceRow]) -> Result<RecordBatch> {
    let table = Table::new(instrument_reference_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let mut cells = table.row();
        table.set(
            &mut cells,
            "instrument_id",
            Cell::Str(row.instrument_id.clone()),
        )?;
        table.set(&mut cells, "market", Cell::Str(row.market.clone()))?;
        table.set(&mut cells, "as_of_date", Cell::Date(row.as_of_date))?;
        table.set(&mut cells, "source_id", Cell::Str(row.source_id.clone()))?;
        table.set(
            &mut cells,
            "source_revision",
            Cell::Str(row.source_revision.clone()),
        )?;
        for (name, value) in REFERENCE_TEXT_COLUMNS.iter().zip(&row.texts) {
            table.set(&mut cells, name, Cell::opt_str(value.clone()))?;
        }
        for (name, value) in REFERENCE_NUMBER_COLUMNS.iter().zip(&row.numbers) {
            table.set(&mut cells, name, Cell::opt_f64(*value))?;
        }
        table.set(
            &mut cells,
            "available_at_ns",
            Cell::opt_i64(row.available_at_ns),
        )?;
        table.set(&mut cells, "ingested_at_ns", Cell::I64(row.ingested_at_ns))?;
        table.set(&mut cells, "quality", Cell::Str(row.quality.clone()))?;
        table.set(&mut cells, "revision", Cell::U32(row.revision))?;
        out.push(cells);
    }
    table.batch(&out)
}

/// Rows of an `instrument_reference.v1` batch.
pub fn reference_rows(batch: &RecordBatch) -> Result<Vec<ReferenceRow>> {
    let ids = column::<StringArray>(batch, "instrument_id")?;
    let markets = column::<StringArray>(batch, "market")?;
    let dates = column::<Date32Array>(batch, "as_of_date")?;
    let sources = column::<StringArray>(batch, "source_id")?;
    let revisions = column::<StringArray>(batch, "source_revision")?;
    let texts: Vec<&StringArray> = REFERENCE_TEXT_COLUMNS
        .iter()
        .map(|name| column::<StringArray>(batch, name))
        .collect::<Result<_>>()?;
    let numbers: Vec<&Float64Array> = REFERENCE_NUMBER_COLUMNS
        .iter()
        .map(|name| column::<Float64Array>(batch, name))
        .collect::<Result<_>>()?;
    let available = column::<Int64Array>(batch, "available_at_ns")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns")?;
    let quality = column::<StringArray>(batch, "quality")?;
    let revision = column::<UInt32Array>(batch, "revision")?;
    Ok((0..batch.num_rows())
        .map(|i| ReferenceRow {
            instrument_id: ids.value(i).to_string(),
            market: markets.value(i).to_string(),
            as_of_date: dates.value(i),
            source_id: sources.value(i).to_string(),
            source_revision: revisions.value(i).to_string(),
            texts: texts
                .iter()
                .map(|a| opt_str(a, i).map(str::to_string))
                .collect(),
            numbers: numbers.iter().map(|a| opt_f64(a, i)).collect(),
            available_at_ns: opt_i64(available, i),
            ingested_at_ns: ingested.value(i),
            quality: quality.value(i).to_string(),
            revision: u32_at(revision, i),
        })
        .collect())
}

/// `fundamental_periods.v1` batch of `rows`.
pub fn period_batch(rows: &[PeriodRow]) -> Result<RecordBatch> {
    let table = Table::new(fundamental_periods_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let mut cells = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut cells, "instrument_id", s(&row.instrument_id))?;
        table.set(&mut cells, "market", s(&row.market))?;
        table.set(&mut cells, "period", s(&row.period))?;
        table.set(&mut cells, "period_type", s(&row.period_type))?;
        table.set(&mut cells, "fiscal_year", Cell::I32(row.fiscal_year))?;
        table.set(
            &mut cells,
            "fiscal_quarter",
            Cell::opt_i32(row.fiscal_quarter),
        )?;
        table.set(&mut cells, "statement_scope", s(&row.statement_scope))?;
        table.set(&mut cells, "currency", s(&row.currency))?;
        table.set(&mut cells, "unit", Cell::I64(row.unit))?;
        table.set(
            &mut cells,
            "income_basis",
            Cell::opt_str(row.income_basis.clone()),
        )?;
        table.set(
            &mut cells,
            "cash_flow_basis",
            Cell::opt_str(row.cash_flow_basis.clone()),
        )?;
        table.set(&mut cells, "coverage", Cell::F64(row.coverage))?;
        table.set(
            &mut cells,
            "proxy_fields",
            Cell::StrList(row.proxy_fields.clone()),
        )?;
        for (name, value) in PERIOD_NUMBER_COLUMNS.iter().zip(&row.numbers) {
            table.set(&mut cells, name, Cell::opt_f64(*value))?;
        }
        table.set(&mut cells, "source_id", s(&row.source_id))?;
        table.set(&mut cells, "source_revision", s(&row.source_revision))?;
        table.set(
            &mut cells,
            "available_date",
            Cell::opt_date(row.available_date),
        )?;
        table.set(&mut cells, "ingested_at_ns", Cell::I64(row.ingested_at_ns))?;
        table.set(&mut cells, "quality", s(&row.quality))?;
        table.set(&mut cells, "revision", Cell::U32(row.revision))?;
        out.push(cells);
    }
    table.batch(&out)
}

/// Rows of a `fundamental_periods.v1` batch.
pub fn period_rows(batch: &RecordBatch) -> Result<Vec<PeriodRow>> {
    let text = |name: &str| column::<StringArray>(batch, name);
    let ids = text("instrument_id")?;
    let markets = text("market")?;
    let period = text("period")?;
    let period_type = text("period_type")?;
    let years = column::<Int32Array>(batch, "fiscal_year")?;
    let quarters = column::<Int32Array>(batch, "fiscal_quarter")?;
    let scope = text("statement_scope")?;
    let currency = text("currency")?;
    let unit = column::<Int64Array>(batch, "unit")?;
    let income_basis = text("income_basis")?;
    let cash_basis = text("cash_flow_basis")?;
    let coverage = column::<Float64Array>(batch, "coverage")?;
    let proxies = column::<ListArray>(batch, "proxy_fields")?;
    let numbers: Vec<&Float64Array> = PERIOD_NUMBER_COLUMNS
        .iter()
        .map(|name| column::<Float64Array>(batch, name))
        .collect::<Result<_>>()?;
    let source_id = text("source_id")?;
    let source_revision = text("source_revision")?;
    let available = column::<Date32Array>(batch, "available_date")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns")?;
    let quality = text("quality")?;
    let revision = column::<UInt32Array>(batch, "revision")?;
    Ok((0..batch.num_rows())
        .map(|i| PeriodRow {
            instrument_id: ids.value(i).to_string(),
            market: markets.value(i).to_string(),
            period: period.value(i).to_string(),
            period_type: period_type.value(i).to_string(),
            fiscal_year: years.value(i),
            fiscal_quarter: opt_i32(quarters, i),
            statement_scope: scope.value(i).to_string(),
            currency: currency.value(i).to_string(),
            unit: unit.value(i),
            income_basis: opt_str(income_basis, i).map(str::to_string),
            cash_flow_basis: opt_str(cash_basis, i).map(str::to_string),
            coverage: coverage.value(i),
            proxy_fields: str_list(proxies, i),
            numbers: numbers.iter().map(|a| opt_f64(a, i)).collect(),
            source_id: source_id.value(i).to_string(),
            source_revision: source_revision.value(i).to_string(),
            available_date: opt_date(available, i),
            ingested_at_ns: ingested.value(i),
            quality: quality.value(i).to_string(),
            revision: u32_at(revision, i),
        })
        .collect())
}
