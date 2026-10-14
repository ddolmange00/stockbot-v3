//! KR: the OpenDART full statements the provider cache keeps (`provider_cache.v1`
//! `source=dart/kind=financial`, key `financial_<corp>_<year>_<reprt>_<CFS|OFS>`, the
//! `fnlttSinglAcntAll` response verbatim — `stockbot/markets/kr/sources/dart_company_fundamentals.py`
//! wrote it) into `statements.v1` rows ([`super`]).
//!
//! Measured on the live cache (2026-10-14): annual reports (11011) of 2,624 filers 2019–2025, the
//! quarterly ones (11013 1Q · 11012 half · 11014 3Q) of 823 filers 2024–2026; a row carries no
//! period date, only its report's business year, its code and its columns' term labels
//! (`제 50 기 3분기말`).
//!
//! * Columns ([`slots`]): an annual report's `thstrm` is the year, its `frmtrm` / `bfefrmtrm`
//!   the two before as it restates them. A quarterly report's income statement `thstrm` is the
//!   three months, `thstrm_add` the year to date, `frmtrm_q` / `frmtrm_add` the same of the year
//!   before; its cash flow statement's `thstrm` is the year to date (the first quarter's = its
//!   three months), `frmtrm_q` the year before's; its balance sheet's `thstrm` the quarter's end,
//!   `frmtrm` the last fiscal year's end.
//! * Periods: the label is the business year (`fiscal_calendar::period_end`'s — the calendar year
//!   the period ends in), a quarter the fiscal year's (`reprt_code`), the fiscal year ending in the
//!   instrument's fiscal month (`read::fiscal_months_for`, the KIS master's 결산월). A year before
//!   is the same quarter twelve months earlier. The term number (`제 N 기`) is the fiscal year's
//!   identity the derivations pair on ([`super::series`]): a fiscal month that disagrees with the
//!   filer's terms leaves an unpaired quarter, never a wrong one.
//! * Accounts ([`SPECS`], [`BORROWINGS`]): the first id of a line's list with a value in the line's
//!   statements (IS/CIS · BS · CF); else a row without a taxonomy id (`-표준계정코드 미사용-`) whose
//!   name is one of the line's, exactly (trimmed) — the Python normaliser's `account_value` rule.
//!   Rows with an `account_detail` (a component of the equity statement …) are not read. Two
//!   different values of one id (or one name) are ambiguous: the line is not written for that
//!   report (counted). An outflow line is its magnitude; the rest as filed.
//! * The receipt: the rows' `rcept_no`, its first eight digits the day the values are available
//!   from (a corrected report is the corrected receipt's — no value earlier than filed).
//! * Instruments: the corp code's (`opendart_corp_code` reference rows — a preferred share beside
//!   its common), each with the filer's rows; one without a fiscal month is not written (counted).
//!   A filer whose reports state two currencies is not written (counted).
//! * Treasury stock ([`parse_treasury`]): DART's 자기주식 취득 및 처분 현황 (`tesstkAcqsDspsSttus`, the
//!   cache's `source=dart/kind=treasury`, key `treasury_<corp>_<year>_<reprt>` — `stock-filings
//!   dart-statements` writes it), the common shares held at the report's settlement date
//!   (`stlm_dt`): the `보통주` row whose `acqs_mth1` is `총계`, its `trmend_qy` — one line
//!   [`Line::TreasurySharesCommon`] (scope `ISSUER`, a count in `SHARES`), available from the
//!   receipt. Measured (three real responses, 2026-10-14): 005930's annual has a `총계` row per
//!   share kind (all three methods `총계`); 010130's third quarter and 289080's annual are one row
//!   of `-` in every cell — the report states no table (010130 held treasury stock), so it is
//!   **not stated**, never a zero (lead 6e): no row is written and a reader's latest count is the
//!   latest report that stated one. A zero is a stated `0`. A response with numbers but no
//!   common total, or two different totals, is unreadable (counted).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use chrono::{Datelike, NaiveDate};
use serde::Deserialize;

use super::series::{Filed, SeriesReport, finish};
use super::{Basis, Line, LineKind, Scope, StatementRow, bucket_of};
use crate::compute::{CommitReport, read_references, reference_months};
use crate::docstore;
use crate::error::Result;
use crate::fiscal_calendar::{month_end, months_after, period_end};
use crate::provider_cache::{CACHE_SPEC, CacheRow, buckets_of};
use crate::time::{date32, market_tz, session_date};

/// The rule the rows are made by (the `rule_version` column; a change of [`SPECS`] or [`slots`]
/// bumps it).
pub const RULE_VERSION: &str = "statements-kr.2026-10-14.1";

/// A DART row without a taxonomy id.
const NO_CODE: &str = "-표준계정코드 미사용-";

/// The statements a line is read in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Div {
    /// The income statement (`IS`) or the comprehensive one (`CIS`).
    Income,
    /// The balance sheet (`BS`).
    Balance,
    /// The cash flow statement (`CF`).
    Cash,
}

impl Div {
    fn of(sj_div: &str) -> Option<Div> {
        match sj_div {
            "IS" | "CIS" => Some(Div::Income),
            "BS" => Some(Div::Balance),
            "CF" => Some(Div::Cash),
            _ => None,
        }
    }
}

/// How a line's value is signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// As filed.
    AsFiled,
    /// An outflow, its magnitude (DART files them mostly positive, some negative).
    Outflow,
}

/// How one line is read.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    /// The line.
    pub line: Line,
    /// Its statements.
    pub div: Div,
    /// Taxonomy ids, the first with a value read.
    pub ids: &'static [&'static str],
    /// Names of a row without an id, the first with a value read.
    pub names: &'static [&'static str],
    /// Its sign.
    pub sign: Sign,
}

const fn spec(
    line: Line,
    div: Div,
    ids: &'static [&'static str],
    names: &'static [&'static str],
    sign: Sign,
) -> Spec {
    Spec {
        line,
        div,
        ids,
        names,
        sign,
    }
}

/// Every line but [`Line::BorrowingNet`] ([`BORROWINGS`]). Ids measured on the 2025 annual
/// reports of a 336-filer sample (2026-10-14): e.g. capex is filed under
/// `…ClassifiedAsInvestingActivities` (294 of 336), never under the bare id; the controlling
/// interest's net income in 220 of 274 consolidated reports, none of the separate ones.
pub const SPECS: [Spec; 30] = [
    spec(
        Line::Revenue,
        Div::Income,
        &["ifrs-full_Revenue"],
        &["매출액", "수익(매출액)", "영업수익", "매출"],
        Sign::AsFiled,
    ),
    spec(
        Line::CostOfSales,
        Div::Income,
        &["ifrs-full_CostOfSales"],
        &["매출원가"],
        Sign::AsFiled,
    ),
    spec(
        Line::Sga,
        Div::Income,
        &[
            "dart_TotalSellingGeneralAdministrativeExpenses",
            "ifrs-full_SellingGeneralAndAdministrativeExpense",
        ],
        &["판매비와관리비", "판매비와 관리비"],
        Sign::AsFiled,
    ),
    spec(
        Line::OperatingProfit,
        Div::Income,
        &["dart_OperatingIncomeLoss"],
        &["영업이익", "영업이익(손실)"],
        Sign::AsFiled,
    ),
    spec(
        Line::InterestExpense,
        Div::Income,
        &["ifrs-full_InterestExpense"],
        &["이자비용"],
        Sign::AsFiled,
    ),
    spec(
        Line::FinanceCosts,
        Div::Income,
        &["ifrs-full_FinanceCosts"],
        &["금융원가", "금융비용"],
        Sign::AsFiled,
    ),
    spec(
        Line::PretaxIncome,
        Div::Income,
        &["ifrs-full_ProfitLossBeforeTax"],
        &["법인세비용차감전순이익", "법인세비용차감전순이익(손실)"],
        Sign::AsFiled,
    ),
    spec(
        Line::IncomeTax,
        Div::Income,
        &["ifrs-full_IncomeTaxExpenseContinuingOperations"],
        &["법인세비용", "법인세비용(수익)"],
        Sign::AsFiled,
    ),
    spec(
        Line::NetIncome,
        Div::Income,
        &["ifrs-full_ProfitLoss"],
        &[],
        Sign::AsFiled,
    ),
    spec(
        Line::NetIncomeControlling,
        Div::Income,
        &["ifrs-full_ProfitLossAttributableToOwnersOfParent"],
        &[
            "지배기업의 소유주에게 귀속되는 당기순이익",
            "지배기업 소유주지분",
        ],
        Sign::AsFiled,
    ),
    spec(
        Line::EpsBasic,
        Div::Income,
        &["ifrs-full_BasicEarningsLossPerShare"],
        &["기본주당이익", "기본주당이익(손실)"],
        Sign::AsFiled,
    ),
    spec(
        Line::EpsDiluted,
        Div::Income,
        &["ifrs-full_DilutedEarningsLossPerShare"],
        &["희석주당이익", "희석주당이익(손실)"],
        Sign::AsFiled,
    ),
    spec(
        Line::Depreciation,
        Div::Cash,
        &["ifrs-full_AdjustmentsForDepreciationExpense"],
        &["감가상각비"],
        Sign::AsFiled,
    ),
    spec(
        Line::Amortisation,
        Div::Cash,
        &["ifrs-full_AdjustmentsForAmortisationExpense"],
        &["무형자산상각비"],
        Sign::AsFiled,
    ),
    spec(
        Line::DepreciationAmortisation,
        Div::Cash,
        &["ifrs-full_AdjustmentsForDepreciationAndAmortisationExpense"],
        &[],
        Sign::AsFiled,
    ),
    spec(
        Line::OperatingCashFlow,
        Div::Cash,
        &["ifrs-full_CashFlowsFromUsedInOperatingActivities"],
        &["영업활동현금흐름", "영업활동으로 인한 현금흐름"],
        Sign::AsFiled,
    ),
    spec(
        Line::InvestingCashFlow,
        Div::Cash,
        &["ifrs-full_CashFlowsFromUsedInInvestingActivities"],
        &["투자활동현금흐름", "투자활동으로 인한 현금흐름"],
        Sign::AsFiled,
    ),
    spec(
        Line::FinancingCashFlow,
        Div::Cash,
        &["ifrs-full_CashFlowsFromUsedInFinancingActivities"],
        &["재무활동현금흐름", "재무활동으로 인한 현금흐름"],
        Sign::AsFiled,
    ),
    spec(
        Line::CapexPpe,
        Div::Cash,
        &[
            "ifrs-full_PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
            "ifrs-full_PurchaseOfPropertyPlantAndEquipment",
        ],
        &["유형자산의 취득"],
        Sign::Outflow,
    ),
    spec(
        Line::CapexIntangible,
        Div::Cash,
        &[
            "ifrs-full_PurchaseOfIntangibleAssetsClassifiedAsInvestingActivities",
            "dart_PurchaseOfIntangibleAssetsOtherThanGoodwill",
            "ifrs-full_PurchaseOfIntangibleAssets",
        ],
        &["무형자산의 취득"],
        Sign::Outflow,
    ),
    spec(
        Line::DividendsPaid,
        Div::Cash,
        &[
            "ifrs-full_DividendsPaidClassifiedAsFinancingActivities",
            "ifrs-full_DividendsPaidToEquityHoldersOfParentClassifiedAsFinancingActivities",
            "ifrs-full_DividendsPaidClassifiedAsOperatingActivities",
        ],
        &["배당금의 지급", "배당금지급", "배당금 지급"],
        Sign::Outflow,
    ),
    spec(
        Line::Buybacks,
        Div::Cash,
        &[
            "dart_AcquisitionOfTreasuryShares",
            "ifrs-full_PurchaseOfTreasuryShares",
            "ifrs-full_PaymentsToAcquireOrRedeemEntitysShares",
        ],
        &["자기주식의 취득", "자기주식 취득", "자기주식취득"],
        Sign::Outflow,
    ),
    spec(
        Line::Receivables,
        Div::Balance,
        &[
            "ifrs-full_TradeAndOtherCurrentReceivables",
            "ifrs-full_CurrentTradeReceivables",
            "dart_ShortTermTradeReceivable",
        ],
        &["매출채권", "매출채권 및 기타채권", "매출채권및기타채권"],
        Sign::AsFiled,
    ),
    spec(
        Line::Inventory,
        Div::Balance,
        &["ifrs-full_Inventories"],
        &["재고자산"],
        Sign::AsFiled,
    ),
    spec(
        Line::CurrentAssets,
        Div::Balance,
        &["ifrs-full_CurrentAssets"],
        &["유동자산"],
        Sign::AsFiled,
    ),
    spec(
        Line::Ppe,
        Div::Balance,
        &["ifrs-full_PropertyPlantAndEquipment"],
        &["유형자산"],
        Sign::AsFiled,
    ),
    spec(
        Line::Intangibles,
        Div::Balance,
        &[
            "ifrs-full_IntangibleAssetsOtherThanGoodwill",
            "ifrs-full_IntangibleAssetsAndGoodwill",
        ],
        &["무형자산"],
        Sign::AsFiled,
    ),
    spec(
        Line::Goodwill,
        Div::Balance,
        &["ifrs-full_Goodwill", "dart_GoodwillGross"],
        &["영업권"],
        Sign::AsFiled,
    ),
    spec(
        Line::Payables,
        Div::Balance,
        &[
            "ifrs-full_TradeAndOtherCurrentPayables",
            "ifrs-full_TradeAndOtherCurrentPayablesToTradeSuppliers",
            "dart_ShortTermTradePayables",
            "ifrs-full_TradeAndOtherPayablesToTradeSuppliers",
        ],
        &["매입채무", "매입채무 및 기타채무", "매입채무및기타채무"],
        Sign::AsFiled,
    ),
    spec(
        Line::EquityControlling,
        Div::Balance,
        &["ifrs-full_EquityAttributableToOwnersOfParent"],
        &["지배기업의 소유주에게 귀속되는 자본", "지배기업 소유주지분"],
        Sign::AsFiled,
    ),
];

/// [`Line::BorrowingNet`]: every proceeds of borrowings and bonds (magnitude) less every
/// repayment (magnitude), plus a filed net change of current borrowings (as filed); none of them
/// filed = no value.
pub struct Borrowings {
    /// Proceeds ids.
    pub proceeds_ids: &'static [&'static str],
    /// Proceeds names (rows without an id).
    pub proceeds_names: &'static [&'static str],
    /// Repayment ids.
    pub repayment_ids: &'static [&'static str],
    /// Repayment names.
    pub repayment_names: &'static [&'static str],
    /// Net change ids.
    pub net_ids: &'static [&'static str],
}

/// The borrowing flows (ids of the 2025 sample, 248 of 274 consolidated reports file one).
pub const BORROWINGS: Borrowings = Borrowings {
    proceeds_ids: &[
        "dart_ProceedsFromShortTermBorrowings",
        "dart_ProceedsFromLongTermBorrowings",
        "dart_ProceedsFromBonds",
        "dart_ProceedsFromConvertibleBonds",
        "dart_ProceedsFromIssuingConvertibleBonds",
        "dart_ProceedsFromExchangeableBond",
        "ifrs-full_ProceedsFromBorrowingsClassifiedAsFinancingActivities",
        "ifrs-full_ProceedsFromCurrentBorrowings",
        "ifrs-full_ProceedsFromNoncurrentBorrowings",
        "ifrs-full_ProceedsFromIssueOfBondsNotesAndDebentures",
    ],
    proceeds_names: &["단기차입금의 차입", "장기차입금의 차입", "사채의 발행"],
    repayment_ids: &[
        "dart_RepaymentsOfShortTermBorrowings",
        "dart_RepaymentsOfLongTermBorrowings",
        "dart_RepaymentsOfBonds",
        "dart_RepaymentsOfConvertibleBonds",
        "dart_RepaymentsOfBondWithWarrant",
        "ifrs-full_RepaymentsOfBorrowingsClassifiedAsFinancingActivities",
        "ifrs-full_RepaymentsOfCurrentBorrowings",
        "ifrs-full_RepaymentsOfNoncurrentBorrowings",
        "ifrs-full_RepaymentsOfBondsNotesAndDebentures",
    ],
    repayment_names: &[
        "단기차입금의 상환",
        "장기차입금의 상환",
        "사채의 상환",
        "유동성장기부채의 상환",
    ],
    net_ids: &["ifrs-full_CashFlowsFromUsedInIncreaseDecreaseInCurrentBorrowings"],
};

/// What a line's KR value is looked for under (a report's cause names it).
pub fn accounts_of(line: Line) -> Vec<&'static str> {
    if line == Line::TreasurySharesCommon {
        return vec!["tesstkAcqsDspsSttus 보통주 총계 기말 수량"];
    }
    if line == Line::TreasuryRetiredCommon {
        return vec!["tesstkAcqsDspsSttus 보통주 총계 소각 수량 (사업보고서)"];
    }
    if line == Line::BorrowingNet {
        let b = &BORROWINGS;
        return [
            b.proceeds_ids,
            b.proceeds_names,
            b.repayment_ids,
            b.repayment_names,
            b.net_ids,
        ]
        .concat();
    }
    SPECS
        .iter()
        .filter(|spec| spec.line == line)
        .flat_map(|spec| spec.ids.iter().chain(spec.names.iter()).copied())
        .collect()
}

/// Every id and name the specs read, to keep a report's rows to those.
fn known() -> &'static (HashSet<&'static str>, HashSet<&'static str>) {
    static KNOWN: OnceLock<(HashSet<&'static str>, HashSet<&'static str>)> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let mut ids: HashSet<&'static str> = HashSet::new();
        let mut names: HashSet<&'static str> = HashSet::new();
        for spec in &SPECS {
            ids.extend(spec.ids.iter().copied());
            names.extend(spec.names.iter().copied());
        }
        let b = &BORROWINGS;
        ids.extend(
            b.proceeds_ids
                .iter()
                .chain(b.repayment_ids)
                .chain(b.net_ids),
        );
        names.extend(b.proceeds_names.iter().chain(b.repayment_names));
        (ids, names)
    })
}

/// A report's kind (`reprt_code`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReportKind {
    /// 1분기보고서 (11013).
    Q1,
    /// 반기보고서 (11012).
    Half,
    /// 3분기보고서 (11014).
    Q3,
    /// 사업보고서 (11011).
    Annual,
}

impl ReportKind {
    /// The kind of a `reprt_code`.
    pub fn of(code: &str) -> Option<ReportKind> {
        match code {
            "11013" => Some(ReportKind::Q1),
            "11012" => Some(ReportKind::Half),
            "11014" => Some(ReportKind::Q3),
            "11011" => Some(ReportKind::Annual),
            _ => None,
        }
    }

    /// Its fiscal quarter; `None` for the year.
    pub fn quarter(self) -> Option<i32> {
        match self {
            ReportKind::Q1 => Some(1),
            ReportKind::Half => Some(2),
            ReportKind::Q3 => Some(3),
            ReportKind::Annual => None,
        }
    }
}

/// A row's amount columns.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Amounts {
    /// `thstrm_amount`.
    pub this: Option<f64>,
    /// `thstrm_add_amount`.
    pub this_add: Option<f64>,
    /// `frmtrm_amount`.
    pub prior: Option<f64>,
    /// `frmtrm_q_amount`.
    pub prior_q: Option<f64>,
    /// `frmtrm_add_amount`.
    pub prior_add: Option<f64>,
    /// `bfefrmtrm_amount`.
    pub before_prior: Option<f64>,
}

/// One amount column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    /// `thstrm_amount`.
    This,
    /// `thstrm_add_amount`.
    ThisAdd,
    /// `frmtrm_amount`.
    Prior,
    /// `frmtrm_q_amount`.
    PriorQ,
    /// `frmtrm_add_amount`.
    PriorAdd,
    /// `bfefrmtrm_amount`.
    BeforePrior,
}

impl Amounts {
    fn get(&self, column: Column) -> Option<f64> {
        match column {
            Column::This => self.this,
            Column::ThisAdd => self.this_add,
            Column::Prior => self.prior,
            Column::PriorQ => self.prior_q,
            Column::PriorAdd => self.prior_add,
            Column::BeforePrior => self.before_prior,
        }
    }
}

/// One kept row of a report: a known id, or a known name of a row without one.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    /// Its statements.
    pub div: Div,
    /// The id, or the name of a row without one.
    pub key: &'static str,
    /// A row without an id.
    pub codeless: bool,
    /// Its amounts.
    pub amounts: Amounts,
}

/// One cached report, kept to the rows the specs read.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The corp code.
    pub corp: String,
    /// The business year label.
    pub year: i32,
    /// Its kind.
    pub kind: ReportKind,
    /// Consolidated or separate.
    pub scope: Scope,
    /// Its receipt number.
    pub receipt: String,
    /// The receipt's day (Date32).
    pub received: i32,
    /// Its currency.
    pub currency: String,
    /// The term number of its `thstrm` columns (`제 N 기`).
    pub term: Option<i64>,
    /// Its kept rows.
    pub accounts: Vec<Account>,
}

#[derive(Deserialize)]
struct Cached {
    payload: Payload,
}

#[derive(Deserialize)]
struct Payload {
    status: Option<String>,
    #[serde(default)]
    list: Vec<DartRow>,
}

#[derive(Deserialize)]
struct DartRow {
    reprt_code: Option<String>,
    bsns_year: Option<String>,
    sj_div: Option<String>,
    account_id: Option<String>,
    account_nm: Option<String>,
    account_detail: Option<String>,
    thstrm_nm: Option<String>,
    thstrm_amount: Option<String>,
    thstrm_add_amount: Option<String>,
    frmtrm_amount: Option<String>,
    frmtrm_q_amount: Option<String>,
    frmtrm_add_amount: Option<String>,
    bfefrmtrm_amount: Option<String>,
    currency: Option<String>,
    rcept_no: Option<String>,
}

/// A DART amount: digits with an optional sign and thousands commas; empty or `-` = none.
fn amount(text: Option<&str>) -> Option<f64> {
    let text = text?.trim().replace(',', "");
    if text.is_empty() || text == "-" {
        return None;
    }
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

/// The term number of a column label (`제 50 기 3분기말` → 50).
pub fn term_of(label: &str) -> Option<i64> {
    let digits: String = label
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The day of a receipt number (`20240516001211` → 2024-05-16).
fn receipt_day(receipt: &str) -> Option<i32> {
    let (y, m, d) = (
        receipt.get(0..4)?.parse().ok()?,
        receipt.get(4..6)?.parse().ok()?,
        receipt.get(6..8)?.parse().ok()?,
    );
    NaiveDate::from_ymd_opt(y, m, d).map(date32)
}

/// The parts of a cache key `financial_<corp>_<year>_<reprt>_<CFS|OFS>`.
pub fn key_parts(key: &str) -> Option<(String, i32, ReportKind, Scope)> {
    let mut parts = key.split('_');
    if parts.next()? != "financial" {
        return None;
    }
    let corp = parts.next()?.to_owned();
    let year = parts.next()?.parse().ok()?;
    let kind = ReportKind::of(parts.next()?)?;
    let scope = match parts.next()? {
        "CFS" => Scope::Cfs,
        "OFS" => Scope::Ofs,
        _ => return None,
    };
    parts.next().is_none().then_some((corp, year, kind, scope))
}

/// One cached report (`Ok(None)` = DART answered no data: status `013`, or an empty list), or why
/// it cannot be read.
///
/// # Errors
///
/// `key` · `json` · `status` · `receipt` · `currency` — what is wrong with it.
pub fn parse_report(key: &str, record: &str) -> std::result::Result<Option<Report>, &'static str> {
    let (corp, year, kind, scope) = key_parts(key).ok_or("key")?;
    let cached: Cached = serde_json::from_str(record).map_err(|_| "json")?;
    match cached.payload.status.as_deref() {
        Some("013") => return Ok(None),
        Some("000") | None => {}
        Some(_) => return Err("status"),
    }
    let rows = cached.payload.list;
    if rows.is_empty() {
        return Ok(None);
    }
    // DART may answer another report for one not filed: the rows must be the report asked.
    let code = match kind {
        ReportKind::Q1 => "11013",
        ReportKind::Half => "11012",
        ReportKind::Q3 => "11014",
        ReportKind::Annual => "11011",
    };
    let year_text = year.to_string();
    if rows.iter().any(|row| {
        row.reprt_code.as_deref().is_some_and(|c| c != code)
            || row.bsns_year.as_deref().is_some_and(|y| y != year_text)
    }) {
        return Err("report_mismatch");
    }
    let receipt = rows
        .iter()
        .find_map(|row| row.rcept_no.clone().filter(|r| !r.is_empty()))
        .ok_or("receipt")?;
    let received = receipt_day(&receipt).ok_or("receipt")?;
    let currencies: HashSet<&str> = rows
        .iter()
        .filter_map(|row| row.currency.as_deref().filter(|c| !c.is_empty()))
        .collect();
    let currency = match currencies.len() {
        1 => currencies.into_iter().next().unwrap_or_default().to_owned(),
        _ => return Err("currency"),
    };
    let term = rows
        .iter()
        .find_map(|row| row.thstrm_nm.as_deref().and_then(term_of));
    let (ids, names) = known();
    let mut accounts = Vec::new();
    for row in &rows {
        if row
            .account_detail
            .as_deref()
            .is_some_and(|detail| !detail.is_empty() && detail != "-")
        {
            continue;
        }
        let Some(div) = row.sj_div.as_deref().and_then(Div::of) else {
            continue;
        };
        let id = row.account_id.as_deref().unwrap_or_default();
        let (key, codeless) = if let Some(known) = ids.get(id) {
            (*known, false)
        } else if id == NO_CODE
            && let Some(known) = row
                .account_nm
                .as_deref()
                .and_then(|name| names.get(name.trim()))
        {
            (*known, true)
        } else {
            continue;
        };
        accounts.push(Account {
            div,
            key,
            codeless,
            amounts: Amounts {
                this: amount(row.thstrm_amount.as_deref()),
                this_add: amount(row.thstrm_add_amount.as_deref()),
                prior: amount(row.frmtrm_amount.as_deref()),
                prior_q: amount(row.frmtrm_q_amount.as_deref()),
                prior_add: amount(row.frmtrm_add_amount.as_deref()),
                before_prior: amount(row.bfefrmtrm_amount.as_deref()),
            },
        });
    }
    Ok(Some(Report {
        corp,
        year,
        kind,
        scope,
        receipt,
        received,
        currency,
        term,
        accounts,
    }))
}

/// One cached treasury-stock report (module doc): the common shares held at its settlement date.
#[derive(Clone, Debug, PartialEq)]
pub struct Treasury {
    /// The corp code.
    pub corp: String,
    /// The business year label.
    pub year: i32,
    /// Its kind.
    pub kind: ReportKind,
    /// Its receipt number.
    pub receipt: String,
    /// The receipt's day (Date32).
    pub received: i32,
    /// The settlement date it states (`stlm_dt`, Date32).
    pub settled: Option<i32>,
    /// The common shares held at the period's end.
    pub common: f64,
    /// The common shares retired over the report's period (the common total's `change_qy_incnr`;
    /// `None` when not stated, `-` included, or two totals state two).
    pub retired_common: Option<f64>,
}

/// The cache key of a treasury-stock report.
pub fn treasury_key(corp: &str, year: i32, kind: ReportKind) -> String {
    let code = match kind {
        ReportKind::Q1 => "11013",
        ReportKind::Half => "11012",
        ReportKind::Q3 => "11014",
        ReportKind::Annual => "11011",
    };
    format!("treasury_{corp}_{year}_{code}")
}

#[derive(Deserialize)]
struct CachedTreasury {
    payload: TreasuryPayload,
}

#[derive(Deserialize)]
struct TreasuryPayload {
    status: Option<String>,
    #[serde(default)]
    list: Vec<TreasuryRow>,
}

#[derive(Deserialize)]
struct TreasuryRow {
    rcept_no: Option<String>,
    acqs_mth1: Option<String>,
    stock_knd: Option<String>,
    trmend_qy: Option<String>,
    change_qy_incnr: Option<String>,
    stlm_dt: Option<String>,
}

/// What one cached treasury-stock report says (module doc).
#[derive(Clone, Debug, PartialEq)]
pub enum TreasuryRead {
    /// DART answered no data (status `013`, or an empty list).
    NoData,
    /// The report states no table (every cell `-`).
    NotStated,
    /// The common shares held at its period end.
    Held(Treasury),
}

/// A DART cell that states nothing.
fn blank(cell: Option<&str>) -> bool {
    cell.map(str::trim)
        .is_none_or(|text| text.is_empty() || text == "-")
}

/// One cached treasury-stock report, or why it cannot be read.
///
/// # Errors
///
/// `key` · `json` · `status` · `receipt` · `treasury_total` (numbers but no `보통주` total with a
/// count, or two different ones).
pub fn parse_treasury(key: &str, record: &str) -> std::result::Result<TreasuryRead, &'static str> {
    let mut parts = key.split('_');
    if parts.next() != Some("treasury") {
        return Err("key");
    }
    let corp = parts.next().ok_or("key")?.to_owned();
    let year: i32 = parts.next().and_then(|y| y.parse().ok()).ok_or("key")?;
    let kind = parts.next().and_then(ReportKind::of).ok_or("key")?;
    if parts.next().is_some() {
        return Err("key");
    }
    let cached: CachedTreasury = serde_json::from_str(record).map_err(|_| "json")?;
    match cached.payload.status.as_deref() {
        Some("013") => return Ok(TreasuryRead::NoData),
        Some("000") | None => {}
        Some(_) => return Err("status"),
    }
    let rows = cached.payload.list;
    if rows.is_empty() {
        return Ok(TreasuryRead::NoData);
    }
    if rows
        .iter()
        .all(|row| blank(row.stock_knd.as_deref()) && blank(row.trmend_qy.as_deref()))
    {
        return Ok(TreasuryRead::NotStated);
    }
    let receipt = rows
        .iter()
        .find_map(|row| row.rcept_no.clone().filter(|r| !r.is_empty()))
        .ok_or("receipt")?;
    let received = receipt_day(&receipt).ok_or("receipt")?;
    let totals: Vec<&TreasuryRow> = rows
        .iter()
        .filter(|row| {
            row.stock_knd.as_deref().map(str::trim) == Some("보통주")
                && row.acqs_mth1.as_deref().map(str::trim) == Some("총계")
        })
        .collect();
    let counts: Vec<f64> = totals
        .iter()
        .filter_map(|row| amount(row.trmend_qy.as_deref()))
        .collect();
    let common = match counts.as_slice() {
        [first, rest @ ..] if rest.iter().all(|count| count == first) => *first,
        [] if !totals.is_empty() && totals.iter().all(|row| blank(row.trmend_qy.as_deref())) => {
            return Ok(TreasuryRead::NotStated);
        }
        _ => return Err("treasury_total"),
    };
    let retired: Vec<f64> = totals
        .iter()
        .filter_map(|row| amount(row.change_qy_incnr.as_deref()))
        .collect();
    let retired_common = match retired.as_slice() {
        [first, rest @ ..] if rest.iter().all(|count| count == first) => Some(*first),
        _ => None,
    };
    let settled = rows
        .iter()
        .find_map(|row| row.stlm_dt.as_deref())
        .and_then(|day| NaiveDate::parse_from_str(day.trim(), "%Y-%m-%d").ok())
        .map(date32);
    Ok(TreasuryRead::Held(Treasury {
        corp,
        year,
        kind,
        receipt,
        received,
        settled,
        common,
        retired_common,
    }))
}

/// One filer's cached filings: its financial reports and its treasury-stock reports, oldest
/// receipt first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filings {
    /// The full statements.
    pub reports: Vec<Report>,
    /// The treasury-stock reports.
    pub treasury: Vec<Treasury>,
}

/// The one value of `key`'s rows (id rows or rows without an id) in `div`'s statements in
/// `column`; `Err` when they state two.
fn one_value(
    report: &Report,
    div: Div,
    key: &str,
    codeless: bool,
    column: Column,
) -> std::result::Result<Option<f64>, ()> {
    let mut found: Option<f64> = None;
    for account in &report.accounts {
        if account.div != div || account.codeless != codeless || account.key != key {
            continue;
        }
        if let Some(value) = account.amounts.get(column) {
            match found {
                Some(held) if held != value => return Err(()),
                _ => found = Some(value),
            }
        }
    }
    Ok(found)
}

/// A line's value in `column` of a report and the account it was read under (an id, or
/// `name:<계정명>` of a row without one); `Err` = ambiguous.
fn line_value(
    report: &Report,
    spec: &Spec,
    column: Column,
) -> std::result::Result<Option<(f64, String)>, ()> {
    let candidates = spec
        .ids
        .iter()
        .map(|id| (*id, false))
        .chain(spec.names.iter().map(|name| (*name, true)));
    for (key, codeless) in candidates {
        if let Some(value) = one_value(report, spec.div, key, codeless, column)? {
            let value = match spec.sign {
                Sign::AsFiled => value,
                Sign::Outflow => value.abs(),
            };
            let account = if codeless {
                format!("name:{key}")
            } else {
                key.to_owned()
            };
            return Ok(Some((value, account)));
        }
    }
    Ok(None)
}

/// [`Line::BorrowingNet`] in `column` and the accounts summed (`Err` = ambiguous).
fn borrowing_value(
    report: &Report,
    column: Column,
) -> std::result::Result<Option<(f64, String)>, ()> {
    let b = &BORROWINGS;
    let mut total = 0.0;
    let mut used: Vec<&str> = Vec::new();
    let groups: [(&[&str], bool, f64); 5] = [
        (b.proceeds_ids, false, 1.0),
        (b.proceeds_names, true, 1.0),
        (b.repayment_ids, false, -1.0),
        (b.repayment_names, true, -1.0),
        (b.net_ids, false, 0.0),
    ];
    for (keys, codeless, sign) in groups {
        for key in keys {
            if let Some(value) = one_value(report, Div::Cash, key, codeless, column)? {
                total += if sign == 0.0 {
                    value
                } else {
                    sign * value.abs()
                };
                used.push(key);
            }
        }
    }
    if used.is_empty() {
        return Ok(None);
    }
    used.sort_unstable();
    Ok(Some((total, format!("borrowing:{}", used.join("+")))))
}

/// Where a column's value lies, relative to its report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// The column.
    pub column: Column,
    /// The value's basis.
    pub basis: Basis,
    /// Fiscal years before the report's.
    pub years_back: i32,
    /// A balance at the last fiscal year end before the report's quarter.
    pub last_year_end: bool,
}

const fn slot(column: Column, basis: Basis, years_back: i32) -> Slot {
    Slot {
        column,
        basis,
        years_back,
        last_year_end: false,
    }
}

/// The columns of a report's statements (module doc).
pub fn slots(kind: ReportKind, div: Div) -> &'static [Slot] {
    use Basis::{Balance, Filed3m, FiledAnnual, FiledYtd};
    use Column::{BeforePrior, Prior, PriorAdd, PriorQ, This, ThisAdd};
    const ANNUAL_FLOW: [Slot; 3] = [
        slot(This, FiledAnnual, 0),
        slot(Prior, FiledAnnual, 1),
        slot(BeforePrior, FiledAnnual, 2),
    ];
    const ANNUAL_BALANCE: [Slot; 3] = [
        slot(This, Balance, 0),
        slot(Prior, Balance, 1),
        slot(BeforePrior, Balance, 2),
    ];
    const QUARTER_BALANCE: [Slot; 2] = [
        slot(This, Balance, 0),
        Slot {
            column: Prior,
            basis: Balance,
            years_back: 0,
            last_year_end: true,
        },
    ];
    const Q1_FLOW: [Slot; 2] = [slot(This, Filed3m, 0), slot(PriorQ, Filed3m, 1)];
    const LATER_INCOME: [Slot; 4] = [
        slot(This, Filed3m, 0),
        slot(ThisAdd, FiledYtd, 0),
        slot(PriorQ, Filed3m, 1),
        slot(PriorAdd, FiledYtd, 1),
    ];
    const LATER_CASH: [Slot; 2] = [slot(This, FiledYtd, 0), slot(PriorQ, FiledYtd, 1)];
    match (kind, div) {
        (ReportKind::Annual, Div::Balance) => &ANNUAL_BALANCE,
        (ReportKind::Annual, _) => &ANNUAL_FLOW,
        (_, Div::Balance) => &QUARTER_BALANCE,
        (ReportKind::Q1, _) => &Q1_FLOW,
        (_, Div::Income) => &LATER_INCOME,
        (_, Div::Cash) => &LATER_CASH,
    }
}

/// A slot's period: `(fiscal_year, quarter, start, end)` (Date32), from the report and the fiscal
/// month.
fn period(
    report: &Report,
    slot: &Slot,
    fiscal_month: u32,
) -> Option<(i32, Option<i32>, Option<i32>, i32)> {
    let quarter = report.kind.quarter();
    if slot.last_year_end {
        let quarter_end = period_end("KR", report.year, quarter, fiscal_month)?;
        let this_year = month_end(quarter_end.year(), fiscal_month)?;
        let year_end = if this_year < quarter_end {
            this_year
        } else {
            month_end(quarter_end.year() - 1, fiscal_month)?
        };
        return Some((year_end.year(), None, None, date32(year_end)));
    }
    let year = report.year - slot.years_back;
    let quarter = if slot.basis == Basis::FiledAnnual {
        None
    } else {
        quarter
    };
    let end = period_end("KR", year, quarter, fiscal_month)?;
    let months = match slot.basis {
        Basis::Balance => return Some((year, quarter, None, date32(end))),
        Basis::FiledAnnual => 12,
        Basis::Filed3m | Basis::Derived3m => 3,
        Basis::FiledYtd => 3 * quarter?,
    };
    let start = months_after(end, -months)?;
    Some((year, quarter, Some(date32(start) + 1), date32(end)))
}

/// What one run of a market found.
#[derive(Clone, Debug, Default)]
pub struct KrRun {
    /// Reports read.
    pub reports: usize,
    /// Reports DART answered no data for.
    pub no_data: usize,
    /// Reports that could not be read, by why.
    pub unreadable: BTreeMap<&'static str, usize>,
    /// Treasury-stock reports read.
    pub treasury_reports: usize,
    /// Treasury-stock reports DART answered no data for.
    pub treasury_no_data: usize,
    /// Treasury-stock reports that state no table (every cell `-`).
    pub treasury_not_stated: usize,
    /// Treasury-stock reports that could not be read, by why.
    pub treasury_unreadable: BTreeMap<&'static str, usize>,
    /// Filers with an instrument.
    pub filers: usize,
    /// Filers in the cache without an instrument (no `opendart_corp_code` row names them).
    pub filers_without_instrument: usize,
    /// Filers whose reports state two currencies.
    pub filers_mixed_currency: usize,
    /// Instruments written.
    pub instruments: usize,
    /// Instruments without a fiscal month (not written).
    pub instruments_without_fiscal_month: usize,
    /// Lines left out of a report for two values of one account, by line.
    pub ambiguous: BTreeMap<&'static str, usize>,
    /// Rows made.
    pub rows: usize,
    /// Rows by line.
    pub rows_by_line: BTreeMap<&'static str, usize>,
    /// The derivations.
    pub series: SeriesReport,
    /// The bucket commits (empty on a dry run).
    pub commits: Vec<CommitReport>,
}

/// The filed values of one filer's filings for an instrument of `fiscal_month` (module doc).
pub fn filed_values(filings: &Filings, fiscal_month: u32, run: &mut KrRun) -> Vec<Filed> {
    let mut out = treasury_values(&filings.treasury, fiscal_month);
    for report in &filings.reports {
        let Some(source_end) = period_end("KR", report.year, report.kind.quarter(), fiscal_month)
        else {
            continue;
        };
        let source_end = date32(source_end);
        let mut push =
            |line: Line,
             div: Div,
             read: &dyn Fn(Column) -> std::result::Result<Option<(f64, String)>, ()>| {
                for slot in slots(report.kind, div) {
                    // A balance-only slot for a flow line and the reverse never meet: `slots` is per
                    // statements.
                    let value = match read(slot.column) {
                        Ok(Some(value)) => value,
                        Ok(None) => continue,
                        Err(()) => {
                            *run.ambiguous.entry(line.code()).or_default() += 1;
                            continue;
                        }
                    };
                    let Some((fiscal_year, quarter, start, end)) =
                        period(report, slot, fiscal_month)
                    else {
                        continue;
                    };
                    let term = report.term.map(|term| {
                        term - i64::from(slot.years_back) - i64::from(slot.last_year_end)
                    });
                    out.push(Filed {
                        fiscal_year,
                        quarter,
                        start,
                        end,
                        basis: slot.basis,
                        scope: report.scope,
                        line,
                        value: value.0,
                        account: value.1,
                        receipt: report.receipt.clone(),
                        available: report.received,
                        restated: slot.years_back > 0 || slot.last_year_end,
                        term,
                        source_end,
                        source_term: report.term,
                        derivation: None,
                    });
                }
            };
        for spec in &SPECS {
            push(spec.line, spec.div, &|column| {
                line_value(report, spec, column)
            });
        }
        push(Line::BorrowingNet, Div::Cash, &|column| {
            borrowing_value(report, column)
        });
    }
    out
}

/// The treasury-stock counts of a filer's reports: each at its settlement date (else the report's
/// period end by the fiscal month), available from its receipt; and an annual report's common
/// shares retired over its fiscal year (a quarterly report's period is not read for it).
fn treasury_values(treasury: &[Treasury], fiscal_month: u32) -> Vec<Filed> {
    let retired = treasury.iter().filter_map(|report| {
        let value = report.retired_common?;
        if report.kind != ReportKind::Annual {
            return None;
        }
        let end = match report.settled {
            Some(day) => day,
            None => date32(period_end("KR", report.year, None, fiscal_month)?),
        };
        let start = crate::fiscal_calendar::months_after(
            chrono::DateTime::from_timestamp(i64::from(end) * 86_400, 0)?.date_naive(),
            -12,
        )?;
        Some(Filed {
            fiscal_year: report.year,
            quarter: None,
            start: Some(date32(start) + 1),
            end,
            basis: Basis::FiledAnnual,
            scope: Scope::Issuer,
            line: Line::TreasuryRetiredCommon,
            value,
            account: "tesstkAcqsDspsSttus:보통주:총계:change_qy_incnr".to_owned(),
            receipt: report.receipt.clone(),
            available: report.received,
            restated: false,
            term: None,
            source_end: end,
            source_term: None,
            derivation: None,
        })
    });
    let held = treasury.iter().filter_map(|report| {
        let quarter = report.kind.quarter();
        let end = match report.settled {
            Some(day) => day,
            None => date32(period_end("KR", report.year, quarter, fiscal_month)?),
        };
        Some(Filed {
            fiscal_year: report.year,
            quarter,
            start: None,
            end,
            basis: Basis::Balance,
            scope: Scope::Issuer,
            line: Line::TreasurySharesCommon,
            value: report.common,
            account: "tesstkAcqsDspsSttus:보통주:총계:trmend_qy".to_owned(),
            receipt: report.receipt.clone(),
            available: report.received,
            restated: false,
            term: None,
            source_end: end,
            source_term: None,
            derivation: None,
        })
    });
    held.chain(retired).collect()
}

/// One instrument's rows from its filer's filings.
fn instrument_rows(
    instrument: &str,
    corp: &str,
    filings: &Filings,
    fiscal_month: u32,
    computed_at_ns: i64,
    run: &mut KrRun,
) -> Vec<StatementRow> {
    let currency = filings
        .reports
        .first()
        .map(|report| report.currency.clone())
        .unwrap_or_default();
    let filed = filed_values(filings, fiscal_month, run);
    let mut series = SeriesReport::default();
    let rows: Vec<StatementRow> = finish(filed, &mut series)
        .into_iter()
        .map(|value| StatementRow {
            instrument_id: instrument.to_owned(),
            market: "KR".to_owned(),
            issuer_code: corp.to_owned(),
            fiscal_year: value.fiscal_year,
            fiscal_quarter: value.quarter,
            period_start: value.start,
            period_end: value.end,
            basis: value.basis,
            scope: value.scope,
            line: value.line,
            value: value.value,
            currency: if value.line.kind() == LineKind::Count {
                "SHARES".to_owned()
            } else {
                currency.clone()
            },
            source_account: value.account,
            source_revision: value.receipt,
            source_period_end: value.source_end,
            derivation: value.derivation,
            restated: value.restated,
            available_date: value.available,
            rule_version: RULE_VERSION.to_owned(),
            computed_at_ns,
        })
        .collect();
    run.series.add(&series);
    for row in &rows {
        *run.rows_by_line.entry(row.line.code()).or_default() += 1;
    }
    run.rows += rows.len();
    rows
}

/// The rows of every instrument of `instruments` (instrument → corp code) from `filings` (corp
/// code → its filings), one bucket at a time handed to `each` — the inputs read, the rows not
/// written ([`produce`] reads and writes).
///
/// # Errors
///
/// What `each` returns.
pub fn make(
    filings: &HashMap<String, Filings>,
    instruments: &BTreeMap<String, String>,
    fiscal_months: &HashMap<String, u32>,
    computed_at_ns: i64,
    run: &mut KrRun,
    mut each: impl FnMut(u32, Vec<StatementRow>, &mut KrRun) -> Result<()>,
) -> Result<()> {
    let mut by_bucket: BTreeMap<u32, Vec<(&str, &str)>> = BTreeMap::new();
    let mut mixed: HashSet<&str> = HashSet::new();
    for (corp, filed) in filings {
        let currencies: HashSet<&str> = filed.reports.iter().map(|r| r.currency.as_str()).collect();
        if currencies.len() > 1 {
            mixed.insert(corp.as_str());
        }
    }
    run.filers_mixed_currency = mixed.len();
    let mut filers: HashSet<&str> = HashSet::new();
    for (instrument, corp) in instruments {
        if !filings.contains_key(corp) || mixed.contains(corp.as_str()) {
            continue;
        }
        if !fiscal_months.contains_key(instrument) {
            run.instruments_without_fiscal_month += 1;
            continue;
        }
        filers.insert(corp.as_str());
        by_bucket
            .entry(bucket_of(instrument))
            .or_default()
            .push((instrument.as_str(), corp.as_str()));
    }
    run.filers = filers.len();
    for (bucket, members) in by_bucket {
        let mut rows = Vec::new();
        for (instrument, corp) in members {
            let Some(filed) = filings.get(corp) else {
                continue;
            };
            let Some(month) = fiscal_months.get(instrument).copied() else {
                continue;
            };
            run.instruments += 1;
            rows.extend(instrument_rows(
                instrument,
                corp,
                filed,
                month,
                computed_at_ns,
                run,
            ));
        }
        each(bucket, rows, run)?;
    }
    Ok(())
}

/// The cached filings of the filers in `wanted` (corp codes), every financial and treasury bucket
/// read once.
///
/// # Errors
///
/// A bucket that cannot be read.
pub fn read_filings(
    lake: &Path,
    wanted: &HashSet<String>,
    run: &mut KrRun,
) -> Result<HashMap<String, Filings>> {
    let mut out: HashMap<String, Filings> = HashMap::new();
    let mut unknown: HashSet<String> = HashSet::new();
    for bucket in 0..buckets_of("financial") {
        let partition = format!("source=dart/kind=financial/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)?;
        for row in rows {
            let Some((corp, ..)) = key_parts(&row.cache_key) else {
                *run.unreadable.entry("key").or_default() += 1;
                continue;
            };
            run.reports += 1;
            if !wanted.contains(&corp) {
                unknown.insert(corp);
                continue;
            }
            match parse_report(&row.cache_key, &row.record) {
                Ok(Some(report)) => out.entry(corp).or_default().reports.push(report),
                Ok(None) => run.no_data += 1,
                Err(why) => *run.unreadable.entry(why).or_default() += 1,
            }
        }
    }
    run.filers_without_instrument = unknown.len();
    for bucket in 0..buckets_of("treasury") {
        let partition = format!("source=dart/kind=treasury/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)?;
        for row in rows {
            run.treasury_reports += 1;
            let corp = row.cache_key.split('_').nth(1).unwrap_or_default();
            if !wanted.contains(corp) {
                continue;
            }
            match parse_treasury(&row.cache_key, &row.record) {
                Ok(TreasuryRead::Held(report)) => out
                    .entry(report.corp.clone())
                    .or_default()
                    .treasury
                    .push(report),
                Ok(TreasuryRead::NoData) => run.treasury_no_data += 1,
                Ok(TreasuryRead::NotStated) => run.treasury_not_stated += 1,
                Err(why) => *run.treasury_unreadable.entry(why).or_default() += 1,
            }
        }
    }
    for filings in out.values_mut() {
        filings
            .reports
            .sort_by(|a, b| (a.received, &a.receipt).cmp(&(b.received, &b.receipt)));
        filings
            .treasury
            .sort_by(|a, b| (a.received, &a.receipt).cmp(&(b.received, &b.receipt)));
    }
    Ok(out)
}

/// The KR instruments and their corp codes, as the reference rows of the market date of `now_ns`
/// state them (`opendart_corp_code`, the latest per instrument).
///
/// # Errors
///
/// A reference partition that cannot be read.
pub fn corp_codes(lake: &Path, now_ns: i64) -> Result<BTreeMap<String, String>> {
    let tz = market_tz("KR")?;
    let Some(day) = session_date(tz, now_ns).map(date32) else {
        return Ok(BTreeMap::new());
    };
    let mut latest: BTreeMap<String, (i32, u32, String)> = BTreeMap::new();
    for row in read_references(lake, "KR", &reference_months(day, day))? {
        if row.source_id != "opendart_corp_code" || row.as_of_date > day {
            continue;
        }
        let Some(code) = row.text("issuer_code") else {
            continue;
        };
        if latest
            .get(&row.instrument_id)
            .is_none_or(|held| (row.as_of_date, row.revision) > (held.0, held.1))
        {
            latest.insert(
                row.instrument_id.clone(),
                (row.as_of_date, row.revision, code.to_owned()),
            );
        }
    }
    Ok(latest
        .into_iter()
        .map(|(instrument, (_, _, code))| (instrument, code))
        .collect())
}

/// The KR run: the instruments' corp codes and fiscal months as of `now_ns`, the cached reports
/// of their filers, the rows — committed one bucket at a time when `commit` (each partition
/// replaced whole; unchanged content writes nothing).
///
/// # Errors
///
/// An input that cannot be read, or a commit the lake refused.
pub fn produce(lake: &Path, now_ns: i64, commit: bool) -> Result<KrRun> {
    let mut run = KrRun::default();
    let instruments = corp_codes(lake, now_ns)?;
    let fiscal_months = crate::read::fiscal_months_for(lake, "KR", now_ns, None)?;
    let wanted: HashSet<String> = instruments.values().cloned().collect();
    let filings = read_filings(lake, &wanted, &mut run)?;
    make(
        &filings,
        &instruments,
        &fiscal_months,
        now_ns,
        &mut run,
        |bucket, rows, run| {
            if commit && !rows.is_empty() {
                run.commits
                    .push(super::commit(lake, "KR", bucket, rows, RULE_VERSION)?);
            }
            Ok(())
        },
    )?;
    Ok(run)
}

#[cfg(test)]
mod tests;
