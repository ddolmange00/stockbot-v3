//! The input rows of the analysis lake: the collector's SQLite staging file and their Arrow
//! form (`instrument_reference.v1/v2`, `fundamental_periods.v1/v2`).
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
use serde_json::Value;
use sha2::{Digest, Sha256};
use stock_lake::analysis_schema::{
    INSTRUMENT_REFERENCE_V1, INSTRUMENT_REFERENCE_V2, INSTRUMENT_REFERENCE_V3,
    PERIOD_NUMBER_COLUMNS, REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS,
    fundamental_periods_schema_v1, fundamental_periods_schema_v2, instrument_reference_schema_v1,
    instrument_reference_schema_v2, instrument_reference_schema_v3,
};

use crate::error::{Result, invalid};
use crate::table::{
    Cell, Table, column, opt_date, opt_f64, opt_i32, opt_i64, opt_str, str_list, u32_at,
};
use crate::time::parse_date;

/// The share kinds a source may declare for its listed shares (`shares_basis`): common listed
/// shares, SEC dilutive weighted-average and SEC common shares outstanding.
pub const SHARES_BASES: [&str; 3] = [
    "COMMON_LISTED",
    "SEC_DILUTED_WAVG",
    "SEC_COMMON_OUTSTANDING",
];

/// One `instrument_reference.v1/v2` row; legacy metadata is unknown.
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
    /// Original reported share kind, never inferred from the source name.
    pub shares_basis: Option<String>,
    /// Original share reporting date, separate from reference observation date.
    pub shares_as_of: Option<i32>,
    /// Original equity reporting date, separate from share and observation dates.
    pub equity_as_of: Option<i32>,
    /// The fiscal year's last month (1–12) the source states (the KIS master's 결산월).
    pub fiscal_month: Option<i32>,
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
    /// Whether the original valuation metadata requires additive v2 storage.
    pub fn has_valuation_metadata(&self) -> bool {
        self.shares_basis.is_some() || self.shares_as_of.is_some() || self.equity_as_of.is_some()
    }

    /// Share kinds must be declared by the source; unknown kinds are not normalized. A fiscal
    /// month is 1–12.
    pub fn validate_valuation_metadata(&self) -> Result<()> {
        if self.fiscal_month.is_some_and(|m| !(1..=12).contains(&m)) {
            return Err(invalid("reference fiscal_month outside 1-12"));
        }
        if self
            .shares_basis
            .as_deref()
            .is_some_and(|basis| !SHARES_BASES.contains(&basis))
        {
            return Err(invalid("reference unknown shares_basis"));
        }
        Ok(())
    }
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
            && self.shares_basis == other.shares_basis
            && self.shares_as_of == other.shares_as_of
            && self.equity_as_of == other.equity_as_of
            && self.fiscal_month == other.fiscal_month
            && self.available_at_ns == other.available_at_ns
            && self.quality == other.quality
    }
}

/// One financial-period row, optionally retaining the v2 original receipts.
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
    /// Exact selected SEC account inputs; absent on legacy rows.
    pub flow_receipt: Option<PeriodReceipt>,
    /// Exact KR cumulative inputs used in quarterly differences.
    pub cash_flow_derivation: Option<PeriodReceipt>,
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
    /// When the row is known: the UTC midnight after its filing (receipt) date — a date-only
    /// receipt counts from the next day — else when this system took it, UTC ns. The one
    /// availability of a filed period (the report, the desk calendar).
    pub fn available_ns(&self) -> i64 {
        const DAY_NS: i64 = 86_400_000_000_000;
        self.available_date
            .map_or(self.ingested_at_ns, |day| (i64::from(day) + 1) * DAY_NS)
    }

    /// Whether this row needs the additive receipt schema.
    pub fn has_receipts(&self) -> bool {
        self.flow_receipt.is_some() || self.cash_flow_derivation.is_some()
    }

    /// Per-account durations for a derived ratio. Legacy rows retain their former semantics;
    /// an original receipt, when present, must positively establish equal completed periods.
    pub fn same_flow_duration(&self, names: &[&str]) -> bool {
        let Some(receipt) = &self.flow_receipt else {
            return true;
        };
        let expected = if self.period_type == "ANNUAL" {
            "ANNUAL"
        } else {
            "QUARTER_3M"
        };
        let mut duration = None;
        for name in names {
            let field = &receipt.value()["fields"][*name];
            let (Some(basis), Some(start), Some(end)) = (
                field["basis"].as_str(),
                field["start"].as_str(),
                field["end"].as_str(),
            ) else {
                return false;
            };
            if basis != expected || field["value"].as_f64().is_none_or(|v| !v.is_finite()) {
                return false;
            }
            let current = (basis, start, end);
            if duration.is_some_and(|held| held != current) {
                return false;
            }
            duration = Some(current);
        }
        duration.is_some()
    }

    /// Source receipt integrity and its association with this period. This is not proof of
    /// provider authenticity or a reconstruction of historical system availability.
    pub fn validate_receipts(&self) -> Result<()> {
        // Old v1 generations may already name a newer normalization revision while having
        // dropped its receipt. Keep them readable as unverified, never fabricate the proof.
        if let Some(receipt) = &self.flow_receipt {
            let value = receipt.value();
            if !value["fields"].is_object() || !value["derived_fields"].is_object() {
                return Err(invalid("SEC receipt fields missing"));
            }
            let quarter = self.fiscal_quarter.map_or(Value::Null, Value::from);
            let cik = value["cik"]
                .as_u64()
                .ok_or_else(|| invalid("SEC receipt CIK missing"))?;
            let slot = self
                .fiscal_quarter
                .map_or_else(|| "FY".to_string(), |q| format!("Q{q}"));
            if value["fiscal_year"] != self.fiscal_year
                || value["fiscal_quarter"] != quarter
                || value["currency"] != self.currency
                || value["unit"] != self.unit
                || self.statement_scope != "CONSOLIDATED"
                || !self
                    .source_revision
                    .starts_with(&format!("sec:{cik}:{}:{slot}:", self.fiscal_year))
                || !self
                    .source_revision
                    .ends_with(&format!(":flow_v2={}", receipt.sha256()))
            {
                return Err(invalid("SEC receipt identity differs from period"));
            }
            for name in [
                "revenue",
                "operating_profit",
                "net_income",
                "operating_cash_flow",
                "eps",
                "interest_paid",
            ] {
                if value["fields"][name].get("value").is_none() {
                    return Err(invalid(format!("SEC receipt {name} missing")));
                }
                check_receipt_number(self.number(name), &value["fields"][name]["value"], name)?;
            }
            for name in [
                "free_cash_flow",
                "interest_coverage",
                "gross_margin_pct",
                "revenue_yoy_pct",
                "operating_profit_yoy_pct",
                "net_income_yoy_pct",
            ] {
                if value["derived_fields"][name].get("value").is_none() {
                    return Err(invalid(format!("SEC receipt derived {name} missing")));
                }
                check_receipt_number(
                    self.number(name),
                    &value["derived_fields"][name]["value"],
                    name,
                )?;
            }
        }
        if let Some(receipt) = &self.cash_flow_derivation {
            let value = receipt.value();
            let inputs = value["inputs"]
                .as_array()
                .ok_or_else(|| invalid("cash flow inputs missing"))?;
            if !(1..=2).contains(&inputs.len()) {
                return Err(invalid("cash flow input count invalid"));
            }
            let current = &inputs[0];
            if self.period_type != "QUARTERLY"
                || self.cash_flow_basis.as_deref() != Some("QUARTER_3M")
                || current["period"] != self.period
                || current["fiscal_year"] != self.fiscal_year
                || current["fiscal_quarter"] != self.fiscal_quarter.map_or(Value::Null, Value::from)
                || current["statement_scope"] != self.statement_scope
                || current["currency"] != self.currency
                || current["unit"] != self.unit
                || current["income_basis"].as_str()
                    != Some(self.income_basis.as_deref().unwrap_or(""))
                || self.source_revision != format!("cashflow_v2_{}", &receipt.sha256()[..24])
            {
                return Err(invalid("cash flow receipt identity differs from period"));
            }
            check_receipt_number(
                self.number("operating_profit"),
                &current["operating_profit"],
                "operating_profit",
            )?;
            let quarter = current["fiscal_quarter"]
                .as_i64()
                .ok_or_else(|| invalid("cash flow quarter missing"))?;
            if !(1..=4).contains(&quarter) || current["cash_flow_basis"] != "YTD_CUMULATIVE" {
                return Err(invalid("cash flow input basis invalid"));
            }
            if inputs.len() == 1 {
                if quarter != 1 || value["method"] != "Q1_IDENTITY" {
                    return Err(invalid("cash flow identity requires Q1"));
                }
            } else {
                let prior = &inputs[1];
                if value["method"] != "YTD_DIFFERENCE"
                    || self.statement_scope == "UNKNOWN"
                    || prior["fiscal_quarter"].as_i64() != Some(quarter - 1)
                    || prior["cash_flow_basis"] != "YTD_CUMULATIVE"
                    || ["fiscal_year", "statement_scope", "currency", "unit"]
                        .iter()
                        .any(|key| prior[*key] != current[*key])
                {
                    return Err(invalid("cash flow difference inputs incompatible"));
                }
            }
            for name in ["operating_cash_flow", "free_cash_flow", "interest_paid"] {
                let c = receipt_number(&current[name], name)?;
                let p = if inputs.len() == 1 {
                    Some(0.0)
                } else {
                    receipt_number(&inputs[1][name], name)?
                };
                let derived = c.zip(p).map(|(c, p)| c - p).filter(|v| v.is_finite());
                if self.number(name) != derived {
                    return Err(invalid(format!(
                        "cash flow difference {name} differs from original inputs"
                    )));
                }
            }
        }
        Ok(())
    }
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

/// The SEC flow receipt rules a period may carry (`FinancialFlowReceipt.RULES`): v2 compares a
/// prior year exactly one calendar year earlier, v3 also a 52/53-week fiscal calendar's (G9).
pub const FLOW_RECEIPT_RULES: [&str; 2] = [
    "sec-financial-flow.v2.exact_duration",
    "sec-financial-flow.v3.fiscal_calendar_yoy",
];

/// An immutable original canonical receipt. Hash exact bytes, never reserialize floats to
/// identify Python inputs. Parsed value is only used to verify and expose those inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct PeriodReceipt {
    source: String,
    sha256: String,
    value: Value,
}

impl PeriodReceipt {
    /// Validate the original bytes, hash, schema and source-clock declaration.
    pub fn from_source(source: String, sha256: String, name: &str) -> Result<Self> {
        if hex::encode(Sha256::digest(source.as_bytes())) != sha256 {
            return Err(invalid(format!("{name} original receipt hash mismatch")));
        }
        let value: Value =
            serde_json::from_str(&source).map_err(|e| invalid(format!("{name}: {e}")))?;
        let supported = match name {
            "flow_receipt" => {
                value["schema"] == "financial_flow_receipt.v1"
                    && value["rule_version"]
                        .as_str()
                        .is_some_and(|rule| FLOW_RECEIPT_RULES.contains(&rule))
                    && value["publication_clock"] == "SEC_FILED_DATE_NOT_SYSTEM_AVAILABILITY"
            }
            "cash_flow_derivation" => {
                value["schema"] == "financial_cash_flow_derivation.v1"
                    && value["rule_version"] == "quarterly-cash-flow.v2.scope_basis"
                    && value["input_publication_clocks"] == "NOT_RECONSTRUCTED_FROM_ANALYSIS_CUTOFF"
            }
            _ => false,
        };
        if !supported {
            return Err(invalid(format!("{name} unsupported receipt contract")));
        }
        Ok(Self {
            source,
            sha256,
            value,
        })
    }
    /// Unmodified source bytes.
    pub fn source(&self) -> &str {
        &self.source
    }
    /// SHA256 of unmodified source bytes.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    /// The original source object.
    pub fn value(&self) -> &Value {
        &self.value
    }
}

fn receipt_number(value: &Value, name: &str) -> Result<Option<f64>> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_f64()
        .filter(|v| v.is_finite())
        .map(Some)
        .ok_or_else(|| invalid(format!("receipt {name} must be finite or null")))
}

fn check_receipt_number(number: Option<f64>, value: &Value, name: &str) -> Result<()> {
    if number != receipt_number(value, name)? {
        return Err(invalid(format!(
            "period {name} differs from original receipt"
        )));
    }
    Ok(())
}

fn receipt_pair(
    source: Option<String>,
    sha256: Option<String>,
    name: &str,
) -> Result<Option<PeriodReceipt>> {
    match (source, sha256) {
        (None, None) => Ok(None),
        (Some(source), Some(sha256)) => PeriodReceipt::from_source(source, sha256, name).map(Some),
        _ => Err(invalid(format!("{name} requires source and hash together"))),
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
        let columns = conn
            .prepare("PRAGMA table_info(reference_rows)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let metadata_select = ["shares_basis", "shares_as_of", "equity_as_of"]
            .map(|name| {
                if columns.iter().any(|c| c == name) {
                    name.to_string()
                } else {
                    format!("NULL AS {name}")
                }
            })
            .join(", ");
        let fiscal_select = if columns.iter().any(|c| c == "fiscal_month") {
            "fiscal_month"
        } else {
            "NULL AS fiscal_month"
        };
        let select = format!(
            "SELECT instrument_id, as_of_date, source_id, source_revision, {}, {}, \
             available_at_ns, ingested_at_ns, quality, {metadata_select}, {fiscal_select} \
             FROM reference_rows WHERE market = ?1 ORDER BY instrument_id, as_of_date, source_id",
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
                shares_basis: row.get(7 + texts + numbers)?,
                shares_as_of: opt_day(row.get(8 + texts + numbers)?, "shares_as_of")?,
                equity_as_of: opt_day(row.get(9 + texts + numbers)?, "equity_as_of")?,
                fiscal_month: row
                    .get::<_, Option<i64>>(10 + texts + numbers)?
                    .map(|m| i32::try_from(m).map_err(|_| invalid("reference fiscal_month")))
                    .transpose()?,
                available_at_ns: row.get(4 + texts + numbers)?,
                ingested_at_ns: row.get(5 + texts + numbers)?,
                quality: row.get(6 + texts + numbers)?,
                revision: 0,
            });
        }
    }
    let mut periods = Vec::new();
    {
        // Historical staging is accepted read-only: missing receipt columns are unknown.
        let names = conn
            .prepare("PRAGMA table_info(period_rows)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let receipt_columns = [
            "flow_receipt",
            "flow_receipt_sha256",
            "cash_flow_derivation",
            "cash_flow_derivation_sha256",
        ];
        let extra = receipt_columns
            .iter()
            .map(|name| {
                if names.iter().any(|n| n == name) {
                    *name
                } else {
                    "NULL"
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let select = format!(
            "SELECT instrument_id, period, period_type, fiscal_year, fiscal_quarter, \
             statement_scope, currency, unit, income_basis, cash_flow_basis, coverage, \
             proxy_fields, {}, source_id, source_revision, available_date, ingested_at_ns, \
             quality, {extra} FROM period_rows WHERE market = ?1 ORDER BY instrument_id, period, \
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
            let period = PeriodRow {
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
                flow_receipt: receipt_pair(
                    row.get(17 + numbers)?,
                    row.get(18 + numbers)?,
                    "flow_receipt",
                )?,
                cash_flow_derivation: receipt_pair(
                    row.get(19 + numbers)?,
                    row.get(20 + numbers)?,
                    "cash_flow_derivation",
                )?,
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
            };
            period.validate_receipts()?;
            periods.push(period);
        }
    }
    Ok((references, periods))
}

// ── Arrow ───────────────────────────────────────────────────────────────────

/// v1 for legacy-only rows, v2 when original valuation metadata is present, v3 when a fiscal
/// month is ([`reference_version`]).
pub fn reference_batch(rows: &[ReferenceRow]) -> Result<RecordBatch> {
    let version = reference_version(rows);
    let v3 = version == INSTRUMENT_REFERENCE_V3;
    let v2 = v3 || version == INSTRUMENT_REFERENCE_V2;
    let table = Table::new(if v3 {
        instrument_reference_schema_v3()
    } else if v2 {
        instrument_reference_schema_v2()
    } else {
        instrument_reference_schema_v1()
    });
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        row.validate_valuation_metadata()?;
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
        if v2 {
            table.set(
                &mut cells,
                "shares_basis",
                Cell::opt_str(row.shares_basis.clone()),
            )?;
            table.set(&mut cells, "shares_as_of", Cell::opt_date(row.shares_as_of))?;
            table.set(&mut cells, "equity_as_of", Cell::opt_date(row.equity_as_of))?;
        }
        if v3 {
            table.set(&mut cells, "fiscal_month", Cell::opt_i32(row.fiscal_month))?;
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

/// The contract of a reference snapshot: v3 when a row states a fiscal month, v2 when one has
/// original valuation metadata, else v1.
pub fn reference_version(rows: &[ReferenceRow]) -> &'static str {
    if rows.iter().any(|r| r.fiscal_month.is_some()) {
        INSTRUMENT_REFERENCE_V3
    } else if rows.iter().any(ReferenceRow::has_valuation_metadata) {
        INSTRUMENT_REFERENCE_V2
    } else {
        INSTRUMENT_REFERENCE_V1
    }
}

/// Rows of an `instrument_reference.v1/v2/v3` batch.
pub fn reference_rows(batch: &RecordBatch) -> Result<Vec<ReferenceRow>> {
    let fiscal = if batch.schema().index_of("fiscal_month").is_ok() {
        Some(column::<Int32Array>(batch, "fiscal_month")?)
    } else {
        None
    };
    let basis = if batch.schema().index_of("shares_basis").is_ok() {
        Some(column::<StringArray>(batch, "shares_basis")?)
    } else {
        None
    };
    let shares_date = if batch.schema().index_of("shares_as_of").is_ok() {
        Some(column::<Date32Array>(batch, "shares_as_of")?)
    } else {
        None
    };
    let equity_date = if batch.schema().index_of("equity_as_of").is_ok() {
        Some(column::<Date32Array>(batch, "equity_as_of")?)
    } else {
        None
    };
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
    (0..batch.num_rows())
        .map(|i| {
            let row = ReferenceRow {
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
                shares_basis: basis.and_then(|a| opt_str(a, i)).map(str::to_string),
                shares_as_of: shares_date.and_then(|a| opt_date(a, i)),
                equity_as_of: equity_date.and_then(|a| opt_date(a, i)),
                fiscal_month: fiscal.and_then(|a| opt_i32(a, i)),
                available_at_ns: opt_i64(available, i),
                ingested_at_ns: ingested.value(i),
                quality: quality.value(i).to_string(),
                revision: u32_at(revision, i),
            };
            row.validate_valuation_metadata()?;
            Ok(row)
        })
        .collect()
}

/// v1 for legacy-only rows; additive v2 when at least one selected-input receipt exists.
pub fn period_batch(rows: &[PeriodRow]) -> Result<RecordBatch> {
    let v2 = rows.iter().any(PeriodRow::has_receipts);
    let table = Table::new(if v2 {
        fundamental_periods_schema_v2()
    } else {
        fundamental_periods_schema_v1()
    });
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        row.validate_receipts()?;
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
        if v2 {
            for (name, receipt) in [
                ("flow_receipt", &row.flow_receipt),
                ("cash_flow_derivation", &row.cash_flow_derivation),
            ] {
                table.set(
                    &mut cells,
                    name,
                    Cell::opt_str(receipt.as_ref().map(|r| r.source().to_string())),
                )?;
                table.set(
                    &mut cells,
                    &format!("{name}_sha256"),
                    Cell::opt_str(receipt.as_ref().map(|r| r.sha256().to_string())),
                )?;
            }
        }
        out.push(cells);
    }
    table.batch(&out)
}

/// Rows of a v1 or v2 batch. Original v1 proof absence remains unknown.
pub fn period_rows(batch: &RecordBatch) -> Result<Vec<PeriodRow>> {
    let optional_text = |name: &str| -> Result<Option<&StringArray>> {
        if batch.schema().index_of(name).is_ok() {
            column::<StringArray>(batch, name).map(Some)
        } else {
            Ok(None)
        }
    };
    let flow = optional_text("flow_receipt")?;
    let flow_sha = optional_text("flow_receipt_sha256")?;
    let cash = optional_text("cash_flow_derivation")?;
    let cash_sha = optional_text("cash_flow_derivation_sha256")?;
    let receipt =
        |source: Option<&StringArray>, sha: Option<&StringArray>, i: usize, name: &str| {
            receipt_pair(
                source.and_then(|a| opt_str(a, i)).map(str::to_string),
                sha.and_then(|a| opt_str(a, i)).map(str::to_string),
                name,
            )
        };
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
    (0..batch.num_rows())
        .map(|i| {
            let row = PeriodRow {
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
                flow_receipt: receipt(flow, flow_sha, i, "flow_receipt")?,
                cash_flow_derivation: receipt(cash, cash_sha, i, "cash_flow_derivation")?,
                coverage: coverage.value(i),
                proxy_fields: str_list(proxies, i),
                numbers: numbers.iter().map(|a| opt_f64(a, i)).collect(),
                source_id: source_id.value(i).to_string(),
                source_revision: source_revision.value(i).to_string(),
                available_date: opt_date(available, i),
                ingested_at_ns: ingested.value(i),
                quality: quality.value(i).to_string(),
                revision: u32_at(revision, i),
            };
            row.validate_receipts()?;
            Ok(row)
        })
        .collect()
}
