//! The full financial statements (`statements.v1`, RPT-N1 —
//! `docs/research/2026-10-14-report-gaps-design.md` "RPT-N1"): the lines of the company report's
//! statements the filed periods (`fundamental_periods`) do not carry, and the quarters its
//! valuation's trailing twelve months and controlling-interest bases read — one row per
//! instrument × period × line × revision.
//!
//! * KR ([`kr`]): the OpenDART full statements (`fnlttSinglAcntAll`) the provider cache keeps
//!   (`provider_cache.v1` `source=dart/kind=financial`), every bucket read once — no network.
//! * US ([`us`]): the SEC XBRL facts the lake keeps (`sec_facts.v1`, [`crate::sec_facts`]), one
//!   bucket at a time — no network.
//! * Revisions: a period's line as its own report filed it and, where a later report's
//!   comparative columns restate it, the restated value from that report's receipt
//!   (`restated`). A point-in-time reader takes, per period and line, of the revisions available
//!   by its date the one of the latest report period (`source_period_end`), then the latest
//!   receipt ([`as_of`]) — the company report's statements now read the newest basis, a
//!   valuation band or a replay of a past day the value filed by then. Ordering by the report
//!   period, not the receipt alone: a correction of an older report filed after a newer report's
//!   restatement (010130's 2024 annual, corrected 2026-08-13 after the 2025 annual restated its
//!   2024 net income on 2026-06-01) stays on the older basis. A revision equal to the one before
//!   it is not written.
//! * Three-month flows ([`series`]): a quarter filed only year-to-date (KR cash flow) and the
//!   fourth quarter (the fiscal year less its first nine months) are `DERIVED_3M`, only of two
//!   values of one scope, line, account and fiscal year (KR: the same 기수) whose periods meet,
//!   both filed in reports of one fiscal year (one basis — a restated nine months never meets
//!   an unrestated year).
//! * The cache keeps a report's latest version only: a corrected report's values are available
//!   from the correction's receipt, never earlier than filed (a point-in-time reader before it
//!   sees none of them).
//! * A line a report does not carry is not written ([`kr::accounts_of`] names what was looked
//!   for) — never a 0.

pub mod kr;
pub mod series;
pub mod us;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{
    Array, BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array, StringArray,
};
use arrow::record_batch::RecordBatch;
use stock_lake::analysis_schema::{STATEMENTS_DATASET, STATEMENTS_V1, statements_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::docstore::fnv1a32;
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_date, opt_str};

pub use series::SeriesReport;

/// The days one quarter's end may lie after the one before it: three calendar months (89–92) or
/// a 52/53-week year's 13 or 14 weeks (91, 98), with a week's slack either side.
pub const QUARTER_GAP_DAYS: std::ops::RangeInclusive<i32> = 80..=100;

/// Instrument buckets of a market's partitions: a company report reads one (≈ 1/64 of the
/// market's rows), stage 1 every one once.
pub const BUCKETS: u32 = 64;

/// The columns a row is one of (the commit's key): the instrument and [`row_key`] — the lake
/// refuses a NULL key column, and a fiscal year (and its year-end balance) has no
/// `fiscal_quarter`.
const KEY_COLUMNS: [&str; 2] = ["instrument_id", "row_key"];

/// A line of the statements (its code is the `line` column).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Line {
    /// 매출.
    Revenue,
    /// 매출원가.
    CostOfSales,
    /// 판매비와관리비.
    Sga,
    /// 영업이익.
    OperatingProfit,
    /// 이자비용 (the interest expense alone).
    InterestExpense,
    /// 금융원가 (interest with the other finance costs — foreign exchange losses …).
    FinanceCosts,
    /// 법인세차감전이익.
    PretaxIncome,
    /// 법인세 (an expense positive, a benefit negative).
    IncomeTax,
    /// 당기순이익 (with non-controlling interests).
    NetIncome,
    /// 지배주주 순이익.
    NetIncomeControlling,
    /// 기본주당이익 (per share; never derived — a share count moves within a year).
    EpsBasic,
    /// 희석주당이익 (the same).
    EpsDiluted,
    /// 감가상각비 (the cash flow statement's adjustment).
    Depreciation,
    /// 무형자산상각비 (the same).
    Amortisation,
    /// 감가상각비 and 무형자산상각비 filed as one adjustment.
    DepreciationAmortisation,
    /// 영업활동 현금흐름.
    OperatingCashFlow,
    /// 투자활동 현금흐름 (signed as filed).
    InvestingCashFlow,
    /// 재무활동 현금흐름 (signed as filed).
    FinancingCashFlow,
    /// 유형자산의 취득 (an outflow, positive).
    CapexPpe,
    /// 무형자산의 취득 (an outflow, positive).
    CapexIntangible,
    /// 배당금의 지급 (an outflow, positive).
    DividendsPaid,
    /// 자기주식의 취득 (an outflow, positive).
    Buybacks,
    /// 차입 순증감: proceeds less repayments of borrowings and bonds, plus a filed net change.
    BorrowingNet,
    /// 매출채권.
    Receivables,
    /// 재고자산.
    Inventory,
    /// 유동자산.
    CurrentAssets,
    /// 유형자산.
    Ppe,
    /// 무형자산 (goodwill apart where filed apart — `source_account` says which).
    Intangibles,
    /// 영업권.
    Goodwill,
    /// 매입채무.
    Payables,
    /// 지배주주 자본.
    EquityControlling,
    /// The common shares the filer holds as treasury stock at the period's end (a count; DART
    /// 자기주식 취득 및 처분 현황 `tesstkAcqsDspsSttus`, 보통주 총계 기말 수량) — the BPS denominator is the
    /// listed shares less these (G4).
    TreasurySharesCommon,
    /// The common shares retired over a fiscal year (KR: the annual business report's treasury-stock
    /// table, 보통주 총계 소각 `change_qy_incnr`), a count (`SHARES`), scope `ISSUER`.
    TreasuryRetiredCommon,
}

/// What a line's values measure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// Over a period.
    Flow,
    /// Per share over a period.
    PerShare,
    /// At a period's end.
    Balance,
    /// A count of shares: at a period's end (a balance basis) or over a fiscal year (an annual
    /// basis — the shares retired); never derived into quarters.
    Count,
}

impl Line {
    /// Every line, in the statements' order.
    pub const ALL: [Line; 33] = [
        Line::Revenue,
        Line::CostOfSales,
        Line::Sga,
        Line::OperatingProfit,
        Line::InterestExpense,
        Line::FinanceCosts,
        Line::PretaxIncome,
        Line::IncomeTax,
        Line::NetIncome,
        Line::NetIncomeControlling,
        Line::EpsBasic,
        Line::EpsDiluted,
        Line::Depreciation,
        Line::Amortisation,
        Line::DepreciationAmortisation,
        Line::OperatingCashFlow,
        Line::InvestingCashFlow,
        Line::FinancingCashFlow,
        Line::CapexPpe,
        Line::CapexIntangible,
        Line::DividendsPaid,
        Line::Buybacks,
        Line::BorrowingNet,
        Line::Receivables,
        Line::Inventory,
        Line::CurrentAssets,
        Line::Ppe,
        Line::Intangibles,
        Line::Goodwill,
        Line::Payables,
        Line::EquityControlling,
        Line::TreasurySharesCommon,
        Line::TreasuryRetiredCommon,
    ];

    /// Its `line` code.
    pub fn code(self) -> &'static str {
        match self {
            Line::Revenue => "revenue",
            Line::CostOfSales => "cost_of_sales",
            Line::Sga => "sga",
            Line::OperatingProfit => "operating_profit",
            Line::InterestExpense => "interest_expense",
            Line::FinanceCosts => "finance_costs",
            Line::PretaxIncome => "pretax_income",
            Line::IncomeTax => "income_tax",
            Line::NetIncome => "net_income",
            Line::NetIncomeControlling => "net_income_controlling",
            Line::EpsBasic => "eps_basic",
            Line::EpsDiluted => "eps_diluted",
            Line::Depreciation => "depreciation",
            Line::Amortisation => "amortisation",
            Line::DepreciationAmortisation => "depreciation_amortisation",
            Line::OperatingCashFlow => "operating_cash_flow",
            Line::InvestingCashFlow => "investing_cash_flow",
            Line::FinancingCashFlow => "financing_cash_flow",
            Line::CapexPpe => "capex_ppe",
            Line::CapexIntangible => "capex_intangible",
            Line::DividendsPaid => "dividends_paid",
            Line::Buybacks => "buybacks",
            Line::BorrowingNet => "borrowing_net",
            Line::Receivables => "receivables",
            Line::Inventory => "inventory",
            Line::CurrentAssets => "current_assets",
            Line::Ppe => "ppe",
            Line::Intangibles => "intangibles",
            Line::Goodwill => "goodwill",
            Line::Payables => "payables",
            Line::EquityControlling => "equity_controlling",
            Line::TreasurySharesCommon => "treasury_shares_common",
            Line::TreasuryRetiredCommon => "treasury_retired_common",
        }
    }

    /// The line of a `line` code.
    pub fn from_code(code: &str) -> Option<Line> {
        Line::ALL.into_iter().find(|line| line.code() == code)
    }

    /// What its values measure.
    pub fn kind(self) -> LineKind {
        match self {
            Line::EpsBasic | Line::EpsDiluted => LineKind::PerShare,
            Line::TreasurySharesCommon | Line::TreasuryRetiredCommon => LineKind::Count,
            Line::Receivables
            | Line::Inventory
            | Line::CurrentAssets
            | Line::Ppe
            | Line::Intangibles
            | Line::Goodwill
            | Line::Payables
            | Line::EquityControlling => LineKind::Balance,
            _ => LineKind::Flow,
        }
    }
}

/// How a row's value covers its period.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Basis {
    /// A fiscal year, as filed.
    FiledAnnual,
    /// Three months, as filed.
    Filed3m,
    /// The fiscal year to the period's end, as filed.
    FiledYtd,
    /// A balance at the period's end.
    Balance,
    /// Three months, the difference of two filed values ([`series`]).
    Derived3m,
}

impl Basis {
    /// Its `basis` code.
    pub fn code(self) -> &'static str {
        match self {
            Basis::FiledAnnual => "FILED_ANNUAL",
            Basis::Filed3m => "FILED_3M",
            Basis::FiledYtd => "FILED_YTD",
            Basis::Balance => "BALANCE",
            Basis::Derived3m => "DERIVED_3M",
        }
    }

    /// The basis of a `basis` code.
    pub fn from_code(code: &str) -> Option<Basis> {
        [
            Basis::FiledAnnual,
            Basis::Filed3m,
            Basis::FiledYtd,
            Basis::Balance,
            Basis::Derived3m,
        ]
        .into_iter()
        .find(|basis| basis.code() == code)
    }

    /// Three months, filed or derived — a quarter of a trailing twelve months.
    pub fn is_three_months(self) -> bool {
        matches!(self, Basis::Filed3m | Basis::Derived3m)
    }
}

/// Which statements a value is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// DART consolidated (연결).
    Cfs,
    /// DART separate (별도).
    Ofs,
    /// SEC US GAAP (the registrant's consolidated statements).
    UsGaap,
    /// The issuer's own share data (a share count — no statements scope).
    Issuer,
}

impl Scope {
    /// Its `scope` code.
    pub fn code(self) -> &'static str {
        match self {
            Scope::Cfs => "CFS",
            Scope::Ofs => "OFS",
            Scope::UsGaap => "US_GAAP",
            Scope::Issuer => "ISSUER",
        }
    }

    /// The scope of a `scope` code.
    pub fn from_code(code: &str) -> Option<Scope> {
        [Scope::Cfs, Scope::Ofs, Scope::UsGaap, Scope::Issuer]
            .into_iter()
            .find(|scope| scope.code() == code)
    }
}

/// One row of `statements.v1` (the schema's doc).
#[derive(Clone, Debug, PartialEq)]
pub struct StatementRow {
    /// Raw venue ticker.
    pub instrument_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// The filer (DART corp code, SEC CIK).
    pub issuer_code: String,
    /// The market's fiscal year label.
    pub fiscal_year: i32,
    /// 1–4; `None` for a fiscal year and a year-end balance.
    pub fiscal_quarter: Option<i32>,
    /// The period's first day (Date32); `None` for a balance.
    pub period_start: Option<i32>,
    /// The period's last day (Date32).
    pub period_end: i32,
    /// How the value covers the period.
    pub basis: Basis,
    /// Which statements.
    pub scope: Scope,
    /// The line.
    pub line: Line,
    /// The value, in the currency's base unit.
    pub value: f64,
    /// ISO currency.
    pub currency: String,
    /// The account (or tag) read.
    pub source_account: String,
    /// The receipt it was filed in (two, for a derived value).
    pub source_revision: String,
    /// The period end (Date32) of the report that filed it (the later of two, derived).
    pub source_period_end: i32,
    /// A derived value's two filed values (`<basis>:<receipt>-<basis>:<receipt>`).
    pub derivation: Option<String>,
    /// A later report's comparative figure.
    pub restated: bool,
    /// The receipt's date (Date32): from when a reader may use it.
    pub available_date: i32,
    /// The producer's rule version.
    pub rule_version: String,
    /// When the producer ran, UTC ns.
    pub computed_at_ns: i64,
}

impl StatementRow {
    /// Its period and line: what a reader takes one revision of.
    pub fn period_key(&self) -> (i32, Option<i32>, Basis, Scope, Line) {
        (
            self.period_end,
            self.fiscal_quarter,
            self.basis,
            self.scope,
            self.line,
        )
    }
}

/// The bucket of an instrument: FNV-1a (32 bit) of its upper-case bytes, modulo [`BUCKETS`].
pub fn bucket_of(instrument_id: &str) -> u32 {
    fnv1a32(instrument_id.bytes().map(|b| b.to_ascii_uppercase())) % BUCKETS
}

/// Partition of one bucket of a market: `market=<M>/bucket=<NN>`.
pub fn partition(market: &str, bucket: u32) -> String {
    format!("market={market}/bucket={bucket:02}")
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(rows: &[StatementRow]) -> Result<RecordBatch> {
    let table = Table::new(statements_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "issuer_code", s(&r.issuer_code))?;
        table.set(&mut c, "fiscal_year", Cell::I32(r.fiscal_year))?;
        table.set(
            &mut c,
            "fiscal_quarter",
            r.fiscal_quarter.map_or(Cell::Null, Cell::I32),
        )?;
        table.set(
            &mut c,
            "period_start",
            r.period_start.map_or(Cell::Null, Cell::Date),
        )?;
        table.set(&mut c, "period_end", Cell::Date(r.period_end))?;
        table.set(&mut c, "basis", s(r.basis.code()))?;
        table.set(&mut c, "scope", s(r.scope.code()))?;
        table.set(&mut c, "line", s(r.line.code()))?;
        if !r.value.is_finite() {
            return Err(invalid(format!(
                "statements: {} {} {} is not finite",
                r.instrument_id,
                r.line.code(),
                r.period_end
            )));
        }
        table.set(&mut c, "value", Cell::F64(r.value))?;
        table.set(&mut c, "currency", s(&r.currency))?;
        table.set(&mut c, "source_account", s(&r.source_account))?;
        table.set(&mut c, "source_revision", s(&r.source_revision))?;
        table.set(&mut c, "source_period_end", Cell::Date(r.source_period_end))?;
        table.set(&mut c, "derivation", Cell::opt_str(r.derivation.clone()))?;
        table.set(&mut c, "restated", Cell::Bool(r.restated))?;
        table.set(&mut c, "available_date", Cell::Date(r.available_date))?;
        table.set(&mut c, "rule_version", s(&r.rule_version))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(r.computed_at_ns))?;
        table.set(&mut c, "row_key", Cell::Str(row_key(r)))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The row's `row_key` (the schema's doc): [`StatementRow::period_key`] and the receipt — what
/// two rows of one key share ([`commit`]'s check), the quarter absent for a fiscal year.
fn row_key(r: &StatementRow) -> String {
    let (period_end, fiscal_quarter, basis, scope, line) = r.period_key();
    let period_end = crate::time::date_label(period_end);
    let fiscal_quarter = fiscal_quarter.map(|q| q.to_string());
    crate::table::row_key(&[
        Some(period_end.as_str()),
        fiscal_quarter.as_deref(),
        Some(basis.code()),
        Some(scope.code()),
        Some(line.code()),
        Some(r.source_revision.as_str()),
    ])
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have, or a code it does not know.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<StatementRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let (instrument, market, issuer, basis, scope, line) = (
        s("instrument_id")?,
        s("market")?,
        s("issuer_code")?,
        s("basis")?,
        s("scope")?,
        s("line")?,
    );
    let (currency, account, revision, derivation, rule) = (
        s("currency")?,
        s("source_account")?,
        s("source_revision")?,
        s("derivation")?,
        s("rule_version")?,
    );
    let year = column::<Int32Array>(batch, "fiscal_year")?;
    let quarter = column::<Int32Array>(batch, "fiscal_quarter")?;
    let start = column::<Date32Array>(batch, "period_start")?;
    let end = column::<Date32Array>(batch, "period_end")?;
    let source_end = column::<Date32Array>(batch, "source_period_end")?;
    let value = column::<Float64Array>(batch, "value")?;
    let restated = column::<BooleanArray>(batch, "restated")?;
    let available = column::<Date32Array>(batch, "available_date")?;
    let computed = column::<Int64Array>(batch, "computed_at_ns")?;
    let code = |what: &str, text: &str| invalid(format!("statements: unknown {what} {text:?}"));
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push(StatementRow {
            instrument_id: instrument.value(i).to_owned(),
            market: market.value(i).to_owned(),
            issuer_code: issuer.value(i).to_owned(),
            fiscal_year: year.value(i),
            fiscal_quarter: (!quarter.is_null(i)).then(|| quarter.value(i)),
            period_start: opt_date(start, i),
            period_end: end.value(i),
            basis: Basis::from_code(basis.value(i)).ok_or_else(|| code("basis", basis.value(i)))?,
            scope: Scope::from_code(scope.value(i)).ok_or_else(|| code("scope", scope.value(i)))?,
            line: Line::from_code(line.value(i)).ok_or_else(|| code("line", line.value(i)))?,
            value: value.value(i),
            currency: currency.value(i).to_owned(),
            source_account: account.value(i).to_owned(),
            source_revision: revision.value(i).to_owned(),
            source_period_end: source_end.value(i),
            derivation: opt_str(derivation, i).map(str::to_owned),
            restated: restated.value(i),
            available_date: available.value(i),
            rule_version: rule.value(i).to_owned(),
            computed_at_ns: computed.value(i),
        });
    }
    Ok(out)
}

/// Commits one bucket's rows (the partition replaced whole; unchanged content, clock aside,
/// writes nothing). The rows are put in key order first, so a re-run of the same inputs has the
/// same content.
///
/// # Errors
///
/// Two rows of one key, or the lake refused the commit.
pub fn commit(
    lake: &Path,
    market: &str,
    bucket: u32,
    mut rows: Vec<StatementRow>,
    rule_version: &str,
) -> Result<CommitReport> {
    sort(&mut rows);
    if let Some(pair) = rows.windows(2).find(|pair| same_key(&pair[0], &pair[1])) {
        return Err(invalid(format!(
            "statements: two rows of {} {} {:?} {} {} {}",
            pair[0].instrument_id,
            pair[0].period_end,
            pair[0].fiscal_quarter,
            pair[0].basis.code(),
            pair[0].line.code(),
            pair[0].source_revision
        )));
    }
    commit_one(
        lake,
        STATEMENTS_DATASET,
        STATEMENTS_V1,
        &partition(market, bucket),
        batch(&rows)?,
        &KEY_COLUMNS,
        &[format!("rule:{rule_version}")],
    )
}

/// Puts rows in key order.
pub fn sort(rows: &mut [StatementRow]) {
    rows.sort_by(|a, b| {
        (
            &a.instrument_id,
            a.period_end,
            a.fiscal_quarter,
            a.basis,
            a.scope,
            a.line,
            &a.source_revision,
        )
            .cmp(&(
                &b.instrument_id,
                b.period_end,
                b.fiscal_quarter,
                b.basis,
                b.scope,
                b.line,
                &b.source_revision,
            ))
    });
}

fn same_key(a: &StatementRow, b: &StatementRow) -> bool {
    a.instrument_id == b.instrument_id
        && a.period_key() == b.period_key()
        && a.source_revision == b.source_revision
}

/// Every row of `instruments` in `market` (each bucket read once); `None` when the dataset has
/// none of their buckets.
///
/// # Errors
///
/// A bucket that cannot be read.
pub fn read(
    lake: &Path,
    market: &str,
    instruments: &[&str],
) -> Result<Option<HashMap<String, Vec<StatementRow>>>> {
    let mut by_bucket: BTreeMap<u32, Vec<&str>> = BTreeMap::new();
    for instrument in instruments {
        by_bucket
            .entry(bucket_of(instrument))
            .or_default()
            .push(instrument);
    }
    let mut out: HashMap<String, Vec<StatementRow>> = HashMap::new();
    let mut any = false;
    for (bucket, wanted) in by_bucket {
        let Some((_, batches)) =
            read_committed(lake, STATEMENTS_DATASET, &partition(market, bucket))?
        else {
            continue;
        };
        any = true;
        for batch in &batches {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            for i in 0..batch.num_rows() {
                if wanted.contains(&ids.value(i)) {
                    for row in rows_of(&batch.slice(i, 1))? {
                        out.entry(row.instrument_id.clone()).or_default().push(row);
                    }
                }
            }
        }
    }
    Ok(any.then_some(out))
}

/// Every row of `market`, one bucket at a time (all of an instrument's rows together), handed to
/// `each` (stage 1's read: the whole market without holding it twice). Returns the buckets read.
///
/// # Errors
///
/// A bucket that cannot be read, or what `each` returns.
pub fn read_market(
    lake: &Path,
    market: &str,
    mut each: impl FnMut(Vec<StatementRow>) -> Result<()>,
) -> Result<usize> {
    let mut read = 0;
    for bucket in 0..BUCKETS {
        if let Some((_, batches)) =
            read_committed(lake, STATEMENTS_DATASET, &partition(market, bucket))?
        {
            read += 1;
            let mut rows = Vec::new();
            for batch in &batches {
                rows.extend(rows_of(batch)?);
            }
            each(rows)?;
        }
    }
    Ok(read)
}

/// The rows a reader on `as_of` (Date32) sees: per period and line ([`StatementRow::period_key`])
/// of the revisions available by then, the one of the latest report period, then the latest
/// receipt (module doc). In period order.
pub fn as_of<'a>(
    rows: impl IntoIterator<Item = &'a StatementRow>,
    as_of: i32,
) -> Vec<&'a StatementRow> {
    let mut latest: BTreeMap<(i32, Option<i32>, Basis, Scope, Line), &StatementRow> =
        BTreeMap::new();
    for row in rows.into_iter().filter(|row| row.available_date <= as_of) {
        let key = row.period_key();
        let newer = latest.get(&key).is_none_or(|held| {
            (
                row.source_period_end,
                row.available_date,
                &row.source_revision,
            ) > (
                held.source_period_end,
                held.available_date,
                &held.source_revision,
            )
        });
        if newer {
            latest.insert(key, row);
        }
    }
    latest.into_values().collect()
}

/// A trailing twelve months.
#[derive(Clone, Debug, PartialEq)]
pub struct Ttm {
    /// The sum of the four quarters.
    pub value: f64,
    /// The last quarter's `(fiscal_year, fiscal_quarter)` (`TTM@<year>Q<q>`).
    pub through: (i32, i32),
    /// Its end (Date32).
    pub end: i32,
    /// The four quarters' rows, oldest first.
    pub quarters: Vec<StatementRow>,
}

/// The trailing twelve months of `line` in `scope` over the rows a reader sees ([`as_of`]): the
/// three-month values (filed or derived) of the latest quarter seen and the three before it,
/// each starting the day after the one before it ends ([`QUARTER_GAP_DAYS`] apart); `None`
/// without all four (lead 6e: then the latest fiscal year, said so by the reader's period
/// label).
pub fn ttm(seen: &[&StatementRow], line: Line, scope: Scope) -> Option<Ttm> {
    let mut quarters: Vec<&StatementRow> = seen
        .iter()
        .copied()
        .filter(|row| row.line == line && row.scope == scope && row.basis.is_three_months())
        .collect();
    quarters.sort_by_key(|row| row.period_end);
    let last = *quarters.last()?;
    let mut chain = vec![last];
    while chain.len() < 4 {
        let after = chain.last().map(|row| row.period_end)?;
        let previous = quarters.iter().copied().rev().find(|row| {
            QUARTER_GAP_DAYS.contains(&(after - row.period_end))
                && chain
                    .last()
                    .and_then(|next| next.period_start)
                    .is_none_or(|start| start == row.period_end + 1)
        })?;
        chain.push(previous);
    }
    chain.reverse();
    Some(Ttm {
        value: chain.iter().map(|row| row.value).sum(),
        through: (last.fiscal_year, last.fiscal_quarter?),
        end: last.period_end,
        quarters: chain.into_iter().cloned().collect(),
    })
}

#[cfg(test)]
mod round_trip {
    use super::{Basis, Line, Scope, StatementRow, as_of, batch, rows_of};

    fn row(value: f64, receipt: &str, source_end: i32, available: i32) -> StatementRow {
        StatementRow {
            instrument_id: "010130".to_owned(),
            market: "KR".to_owned(),
            issuer_code: "00102858".to_owned(),
            fiscal_year: 2024,
            fiscal_quarter: None,
            period_start: Some(19_723),
            period_end: 20_088,
            basis: Basis::FiledAnnual,
            scope: Scope::Cfs,
            line: Line::NetIncomeControlling,
            value,
            currency: "KRW".to_owned(),
            source_account: "ifrs-full_ProfitLossAttributableToOwnersOfParent".to_owned(),
            source_revision: receipt.to_owned(),
            source_period_end: source_end,
            derivation: None,
            restated: source_end > 20_088,
            available_date: available,
            rule_version: "test".to_owned(),
            computed_at_ns: 1,
        }
    }

    /// A row reads back as written; a reader ranks revisions by the filing report's period, then
    /// the receipt — a later correction of the older report does not replace the newer report's
    /// restatement.
    #[test]
    fn rows_read_back_and_rank_by_the_report_period() {
        let rows = vec![
            row(300.0, "old-corrected", 20_088, 20_678),
            row(190.0, "new-restated", 20_453, 20_605),
        ];
        assert_eq!(
            rows_of(&batch(&rows).expect("a batch")).expect("rows"),
            rows
        );
        let seen = |on: i32| as_of(&rows, on).first().map(|row| row.value);
        assert_eq!(seen(20_600), None);
        assert_eq!(seen(20_650), Some(190.0));
        assert_eq!(seen(20_700), Some(190.0));
    }
}
