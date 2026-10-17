//! Section `statements` (재무제표 요약): the income statement, the balance sheet, the cash flow
//! statement and the quality of earnings, five fiscal years (layout `income_statement`,
//! `balance_sheet`, `cash_flow`, `earnings_quality`).
//!
//! The filed periods (`financials_annual`) carry the headline lines; every other line is the full
//! statements' (`statements.v1`, RPT-N1 — `stock_analysis::statements`) as a reader at the
//! bundle's instant sees them: per fiscal year and line, the latest report basis available by then
//! (a figure a later report restated says so), in the period's own statements (consolidated or
//! separate as the period states; US GAAP). A line the filer does not file is blank with the
//! accounts looked for — never a zero. The same fact is never computed twice: a line the earnings
//! section already states (revenue, operating profit, net income) is cited by its id.
//!
//! Lines with a stated substitute say so in their label: the interest expense where only finance
//! costs are filed (금융원가 — FX losses included), the depreciation filed with the amortisation as
//! one line. EBITDA = operating profit + D&A (the one line, else depreciation + amortisation, else
//! depreciation alone — said); capex = the purchases of PP&E and intangibles filed in the cash flow
//! statement (FCF's own accounts). The turnover days divide period-end balances (DSO by revenue,
//! DIO and DPO by the cost of sales) × 365; ROIC = operating profit × (1 − effective tax rate) ÷
//! (total equity + interest-bearing debt − cash), the period-end balances.

use stock_analysis::report::contract::{Cause, Grade, Row, Unit};
use stock_analysis::staging::PeriodRow;
use stock_analysis::statements::{self, Basis, Line, LineKind, Scope, StatementRow};
use stock_domain::market::MarketId;

use super::{amount, annual, computed_cell, currency, period_cell, period_label};
use crate::report::bundle::sources::{Sources, day_after_ns, statements_cutoff_day};
use crate::report::bundle::{Builder, Num, cause, row, table};

const INPUTS: [&str; 2] = ["statements", "financials_annual"];

/// A computed row's reading of one period: the value with its instant and how it was
/// computed, or why not.
type Compute<'a> = dyn Fn(&PeriodRow) -> Result<(At, &'static str), Cause> + 'a;

/// A value and the instant it became available.
#[derive(Clone, Copy, Debug)]
struct At {
    value: f64,
    available_ns: i64,
}

impl At {
    fn of(row: &StatementRow) -> At {
        At {
            value: row.value,
            available_ns: day_after_ns(row.available_date),
        }
    }

    fn filed(p: &PeriodRow, field: &str, label: &str) -> Result<At, Cause> {
        amount(p, field)
            .map(|value| At {
                value,
                available_ns: p.available_ns(),
            })
            .ok_or_else(|| {
                cause(
                    "FIELD_NOT_FILED",
                    format!("{} {label} 없음", period_label(p)),
                )
            })
    }

    fn and(self, other: At, value: f64) -> At {
        At {
            value,
            available_ns: self.available_ns.max(other.available_ns),
        }
    }
}

/// The full statements a reader at the bundle's instant sees.
struct Full<'a> {
    market: MarketId,
    seen: Result<Vec<&'a StatementRow>, Cause>,
}

impl<'a> Full<'a> {
    fn new(s: &'a Sources) -> Full<'a> {
        Full {
            market: s.market,
            seen: s
                .statements
                .as_ref()
                .map(|rows| statements::as_of(rows, statements_cutoff_day(s.as_of_ns)))
                .map_err(Clone::clone),
        }
    }

    /// The statements a period's own figures are of.
    fn scope(&self, p: &PeriodRow) -> Result<Scope, Cause> {
        match (self.market, p.statement_scope.as_str()) {
            (MarketId::Us, _) => Ok(Scope::UsGaap),
            (MarketId::Kr, "CONSOLIDATED") => Ok(Scope::Cfs),
            (MarketId::Kr, "SEPARATE") => Ok(Scope::Ofs),
            (MarketId::Kr, other) => Err(cause(
                "SCOPE_UNKNOWN",
                format!(
                    "{} 연결·별도 범위 미확인({other}) — 같은 재무제표의 전 계정을 고를 수 없음",
                    period_label(p)
                ),
            )),
        }
    }

    /// The fiscal year's value of `line` (its year-end balance for a balance line), when filed.
    fn line(&self, p: &PeriodRow, line: Line) -> Result<Option<&'a StatementRow>, Cause> {
        let seen = self.seen.as_ref().map_err(Clone::clone)?;
        let scope = self.scope(p)?;
        let basis = if line.kind() == LineKind::Balance {
            Basis::Balance
        } else {
            Basis::FiledAnnual
        };
        Ok(seen.iter().copied().find(|row| {
            row.fiscal_year == p.fiscal_year
                && row.fiscal_quarter.is_none()
                && row.basis == basis
                && row.scope == scope
                && row.line == line
        }))
    }

    /// Why a line is blank: the accounts looked for.
    fn not_filed(&self, p: &PeriodRow, line: Line, label: &str) -> Cause {
        let looked = match self.market {
            MarketId::Kr => statements::kr::accounts_of(line).join(", "),
            MarketId::Us => line.code().to_owned(),
        };
        cause(
            "STATEMENT_LINE_NOT_FILED",
            format!(
                "{} {label} — 공시에 없음 (찾은 계정: {looked})",
                period_label(p)
            ),
        )
    }

    fn need(&self, p: &PeriodRow, line: Line, label: &str) -> Result<&'a StatementRow, Cause> {
        self.line(p, line)?
            .ok_or_else(|| self.not_filed(p, line, label))
    }

    /// D&A and how it was read.
    fn da(&self, p: &PeriodRow) -> Result<(At, &'static str), Cause> {
        if let Some(both) = self.line(p, Line::DepreciationAmortisation)? {
            return Ok((At::of(both), "감가상각비·무형자산상각비 한 줄 공시"));
        }
        let depreciation = At::of(self.need(p, Line::Depreciation, "감가상각비")?);
        Ok(match self.line(p, Line::Amortisation)? {
            Some(amortisation) => {
                let amortisation = At::of(amortisation);
                (
                    depreciation.and(amortisation, depreciation.value + amortisation.value),
                    "감가상각비 + 무형자산상각비",
                )
            }
            None => (depreciation, "감가상각비만 — 무형자산상각비 미공시"),
        })
    }

    /// Capex (the purchases of PP&E and intangibles) and how it was read.
    fn capex(&self, p: &PeriodRow) -> Result<(At, &'static str), Cause> {
        let ppe = self.line(p, Line::CapexPpe)?.map(At::of);
        let intangible = self.line(p, Line::CapexIntangible)?.map(At::of);
        match (ppe, intangible) {
            (Some(a), Some(b)) => Ok((a.and(b, a.value + b.value), "유형 + 무형자산 취득")),
            (Some(a), None) => Ok((a, "유형자산 취득만 — 무형자산 취득 미공시")),
            (None, Some(b)) => Ok((b, "무형자산 취득만 — 유형자산 취득 미공시")),
            (None, None) => Err(self.not_filed(p, Line::CapexPpe, "설비투자")),
        }
    }

    /// EBITDA (operating profit + D&A) and how the D&A was read.
    fn ebitda(&self, p: &PeriodRow) -> Result<(At, &'static str), Cause> {
        let op = At::filed(p, "operating_profit", "영업이익")?;
        let (da, how) = self.da(p)?;
        Ok((op.and(da, op.value + da.value), how))
    }
}

/// A filed full-statements line as evidence (`ST-<period>-<LINE>`).
fn line_cell(
    b: &mut Builder,
    p: &PeriodRow,
    found: &StatementRow,
    label: &str,
    unit: Unit,
) -> Result<String, Cause> {
    let id = format!(
        "ST-{}-{}",
        period_label(p),
        found.line.code().to_ascii_uppercase()
    );
    if b.ids.contains(&id) {
        return Ok(id);
    }
    let restated = if found.restated {
        " · 뒤 보고서 재작성"
    } else {
        ""
    };
    b.number(Num {
        id,
        input: "statements",
        label: format!("{} {label}", period_label(p)),
        value: found.value,
        unit,
        decimals: 0,
        grade: Grade::A,
        source: format!(
            "{} {} · 접수 {}{restated}",
            if found.market == "US" { "SEC" } else { "DART" },
            found.source_account,
            found.source_revision
        ),
        available_ns: day_after_ns(found.available_date),
    })
    .ok_or_else(|| cause("NOT_COMPUTABLE", format!("{} {label}", period_label(p))))
}

/// A computed value as evidence (`ST-<period>-<KEY>`).
#[allow(clippy::too_many_arguments)]
fn computed(
    b: &mut Builder,
    p: &PeriodRow,
    key: &str,
    label: &str,
    how: &str,
    at: At,
    unit: Unit,
    decimals: u32,
) -> Result<String, Cause> {
    let id = format!("ST-{}-{key}", period_label(p));
    if b.ids.contains(&id) {
        return Ok(id);
    }
    b.number(Num {
        id,
        input: "statements",
        label: format!("{} {label} ({how})", period_label(p)),
        value: at.value,
        unit,
        decimals,
        grade: Grade::A,
        source: "재무 전 계정·공시 재무에서 코드 계산".into(),
        available_ns: at.available_ns,
    })
    .ok_or_else(|| cause("NOT_COMPUTABLE", format!("{} {label}", period_label(p))))
}

/// `num ÷ den` (× `scale`), blank on a zero denominator.
fn quotient(p: &PeriodRow, label: &str, num: At, den: At, scale: f64) -> Result<At, Cause> {
    if den.value == 0.0 {
        return Err(cause(
            "DENOMINATOR_ZERO",
            format!("{} {label}: 분모 0", period_label(p)),
        ));
    }
    Ok(num.and(den, num.value / den.value * scale))
}

/// The interest-bearing debt the period files (short-term borrowings + bonds + long-term
/// borrowings), or why none.
fn debt(p: &PeriodRow) -> Result<At, Cause> {
    let filed: Vec<f64> = [
        "short_term_borrowings",
        "bonds_payable",
        "long_term_borrowings",
    ]
    .iter()
    .filter_map(|field| amount(p, field))
    .collect();
    if filed.is_empty() {
        return Err(cause("FIELD_NOT_FILED", "차입금 계정 없음"));
    }
    Ok(At {
        value: filed.iter().sum(),
        available_ns: p.available_ns(),
    })
}

pub(super) fn fill(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
    let full = Full::new(s);
    match &full.seen {
        Ok(_) => b.ok("statements"),
        Err(c) => b.missing("statements", &c.code, c.detail.clone()),
    }
    let list = annual(periods, 5);
    if list.is_empty() {
        return;
    }
    let unit = currency(s.market);
    let input = "financials_annual";
    let columns: Vec<(String, String)> = list
        .iter()
        .map(|p| (period_label(p), period_label(p)))
        .collect();
    let filed = |b: &mut Builder, rid: &str, field: &str, label: &str| -> Row {
        let cells = list
            .iter()
            .map(|p| period_cell(b, p, input, field, label, unit, 0))
            .collect();
        row(rid, label, cells)
    };
    // A full-statements line (`line`), else `instead` with its own label.
    let full_row =
        |b: &mut Builder, rid: &str, label: &str, line: Line, instead: Option<(Line, &str)>| {
            let cells = list
                .iter()
                .map(|p| match full.line(p, line)? {
                    Some(found) => line_cell(b, p, found, label, unit),
                    None => match instead {
                        Some((other, other_label)) => match full.line(p, other)? {
                            Some(found) => line_cell(b, p, found, other_label, unit),
                            None => Err(full.not_filed(p, line, label)),
                        },
                        None => Err(full.not_filed(p, line, label)),
                    },
                })
                .collect();
            row(rid, label, cells)
        };
    // A derived line: `f(p)` in base units, under `FIN-<period>-<ID>`.
    let derived = |b: &mut Builder,
                   rid: &str,
                   label: &str,
                   how: &str,
                   f: &dyn Fn(&PeriodRow) -> Result<f64, Cause>|
     -> Row {
        let cells = list
            .iter()
            .map(|p| {
                let v = f(p)?;
                b.number(Num {
                    id: format!("FIN-{}-{}", period_label(p), rid.to_ascii_uppercase()),
                    input,
                    label: format!("{} {label} ({how})", period_label(p)),
                    value: v,
                    unit,
                    decimals: 0,
                    grade: Grade::A,
                    source: "공시 재무에서 코드 계산".into(),
                    available_ns: p.available_ns(),
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned()))
            })
            .collect();
        row(rid, label, cells)
    };
    // A computed full-statements line: `f(p)` = (value, how).
    let computed_row = |b: &mut Builder,
                        rid: &str,
                        key: &str,
                        label: &str,
                        cell_unit: Unit,
                        decimals: u32,
                        f: &Compute<'_>|
     -> Row {
        let cells = list
            .iter()
            .map(|p| {
                let (at, how) = f(p)?;
                computed(b, p, key, label, how, at, cell_unit, decimals)
            })
            .collect();
        row(rid, label, cells)
    };
    let borrowings = |p: &PeriodRow, parts: &[&str]| -> Result<f64, Cause> {
        let filed: Vec<f64> = parts.iter().filter_map(|f| amount(p, f)).collect();
        if filed.is_empty() {
            Err(cause("FIELD_NOT_FILED", "차입금 계정 없음"))
        } else {
            Ok(filed.iter().sum())
        }
    };

    // Income statement.
    let income = vec![
        filed(b, "revenue", "revenue", "매출"),
        full_row(b, "cost_of_sales", "매출원가", Line::CostOfSales, None),
        derived(
            b,
            "gross_profit",
            "매출총이익",
            "매출 × 매출총이익률",
            &|p| match (amount(p, "revenue"), p.number("gross_margin_pct")) {
                (Some(r), Some(m)) => Ok(r * m / 100.0),
                _ => Err(cause("FIELD_NOT_FILED", "매출 또는 매출총이익률 없음")),
            },
        ),
        full_row(b, "sga", "판매비와관리비", Line::Sga, None),
        filed(b, "operating_profit", "operating_profit", "영업이익"),
        full_row(
            b,
            "interest_expense",
            "이자비용",
            Line::InterestExpense,
            Some((
                Line::FinanceCosts,
                "금융원가 (이자비용 별도 미공시, 외환손실 등 포함)",
            )),
        ),
        full_row(
            b,
            "pretax_income",
            "법인세차감전이익",
            Line::PretaxIncome,
            None,
        ),
        full_row(b, "income_tax", "법인세", Line::IncomeTax, None),
        filed(b, "net_income", "net_income", "당기순이익"),
        full_row(
            b,
            "net_income_controlling",
            "지배주주 순이익",
            Line::NetIncomeControlling,
            None,
        ),
        full_row(
            b,
            "depreciation",
            "감가상각비",
            Line::Depreciation,
            Some((
                Line::DepreciationAmortisation,
                "감가상각비 (무형자산상각비 포함 한 줄 공시)",
            )),
        ),
        computed_row(b, "ebitda", "EBITDA", "EBITDA", unit, 0, &|p| {
            full.ebitda(p)
        }),
    ];
    b.table(table(
        "income_statement",
        "statements",
        "손익계산서",
        &INPUTS,
        columns.clone(),
        income,
        Some(
            "매출총이익 = 매출 × 매출총이익률(공시) · EBITDA = 영업이익 + 감가상각비·무형자산상각비 · \
             재무 전 계정은 각 회계연도를 실은 가장 최근 보고서 기준(재작성이면 표시)"
                .into(),
        ),
    ));

    // Balance sheet.
    let balance = vec![
        filed(
            b,
            "cash_and_equivalents",
            "cash_and_equivalents",
            "현금성자산",
        ),
        full_row(b, "receivables", "매출채권", Line::Receivables, None),
        full_row(b, "inventory", "재고자산", Line::Inventory, None),
        full_row(b, "current_assets", "유동자산", Line::CurrentAssets, None),
        full_row(b, "ppe", "유형자산", Line::Ppe, None),
        full_row(b, "intangibles", "무형자산", Line::Intangibles, None),
        filed(b, "total_assets", "total_assets", "자산총계"),
        full_row(b, "payables", "매입채무", Line::Payables, None),
        filed(b, "short_term_debt", "short_term_borrowings", "단기 차입"),
        derived(
            b,
            "long_term_debt",
            "장기 차입",
            "장기차입금 + 사채",
            &|p| borrowings(p, &["long_term_borrowings", "bonds_payable"]),
        ),
        derived(
            b,
            "debt",
            "이자부 차입금",
            "단기차입금 + 사채 + 장기차입금",
            &|p| debt(p).map(|at| at.value),
        ),
        filed(b, "total_liabilities", "total_liabilities", "부채총계"),
        filed(b, "total_equity", "total_equity", "자본총계"),
        full_row(
            b,
            "equity_controlling",
            "지배주주 자본",
            Line::EquityControlling,
            None,
        ),
        filed(b, "net_debt", "net_debt", "순차입금"),
    ];
    b.table(table(
        "balance_sheet",
        "statements",
        "재무상태표",
        &INPUTS,
        columns.clone(),
        balance,
        Some("무형자산 = 공시된 계정 그대로(영업권 포함 여부는 칸의 출처 계정)".into()),
    ));

    // Cash flow.
    let cash = vec![
        filed(
            b,
            "operating_cash_flow",
            "operating_cash_flow",
            "영업활동 현금흐름",
        ),
        computed_row(b, "capex", "CAPEX", "설비투자", unit, 0, &|p| {
            full.capex(p)
        }),
        filed(b, "free_cash_flow", "free_cash_flow", "잉여현금흐름 (FCF)"),
        full_row(
            b,
            "investing_cash_flow",
            "투자활동 현금흐름",
            Line::InvestingCashFlow,
            None,
        ),
        full_row(
            b,
            "financing_cash_flow",
            "재무활동 현금흐름",
            Line::FinancingCashFlow,
            None,
        ),
        full_row(
            b,
            "dividends_paid",
            "배당금 지급",
            Line::DividendsPaid,
            None,
        ),
        full_row(b, "buybacks", "자기주식 취득", Line::Buybacks, None),
        full_row(b, "net_borrowing", "차입 순증감", Line::BorrowingNet, None),
    ];
    b.table(table(
        "cash_flow",
        "statements",
        "현금흐름표",
        &INPUTS,
        columns.clone(),
        cash,
        Some(
            "설비투자 = 유형 + 무형자산 취득(현금흐름표, FCF 와 같은 계정) · 배당·자기주식은 지급액 · \
             차입 순증감 = 차입·사채 발행 − 상환(+ 공시된 순증감)"
                .into(),
        ),
    ));

    // Quality of earnings and financial strength.
    let ratio = |b: &mut Builder,
                 rid: &str,
                 id: &str,
                 label: &str,
                 num: &dyn Fn(&PeriodRow) -> Option<f64>,
                 den: &dyn Fn(&PeriodRow) -> Option<f64>,
                 unit: Unit|
     -> Row {
        let cells = list
            .iter()
            .map(|p| computed_cell(b, p, input, id, label, num(p), den(p), unit))
            .collect();
        row(rid, label, cells)
    };
    const YEAR_DAYS: f64 = 365.0;
    let days =
        |p: &PeriodRow, line: Line, what: &str, by: &dyn Fn(&PeriodRow) -> Result<At, Cause>| {
            let balance = At::of(full.need(p, line, what)?);
            quotient(p, what, balance, by(p)?, YEAR_DAYS)
        };
    let revenue = |p: &PeriodRow| At::filed(p, "revenue", "매출");
    let cost = |p: &PeriodRow| full.need(p, Line::CostOfSales, "매출원가").map(At::of);
    let dso = |p: &PeriodRow| days(p, Line::Receivables, "매출채권", &revenue);
    let dio = |p: &PeriodRow| days(p, Line::Inventory, "재고자산", &cost);
    let dpo = |p: &PeriodRow| days(p, Line::Payables, "매입채무", &cost);
    let quality = vec![
        ratio(
            b,
            "ocf_to_ni",
            "OCF-NI",
            "영업현금흐름 / 순이익",
            &|p| amount(p, "operating_cash_flow"),
            &|p| amount(p, "net_income"),
            Unit::Multiple,
        ),
        ratio(
            b,
            "accruals",
            "ACCRUAL",
            "발생액 비율 ((순이익 − 영업현금흐름) / 자산)",
            &|p| Some(amount(p, "net_income")? - amount(p, "operating_cash_flow")?),
            &|p| amount(p, "total_assets"),
            Unit::Pct,
        ),
        ratio(
            b,
            "fcf_conversion",
            "FCF-CONVERSION",
            "FCF 전환율 (FCF / 순이익)",
            &|p| amount(p, "free_cash_flow"),
            &|p| amount(p, "net_income"),
            Unit::Pct,
        ),
        computed_row(
            b,
            "dso",
            "DSO",
            "매출채권 회전일수",
            Unit::Days,
            1,
            &|p| dso(p).map(|at| (at, "기말 매출채권 ÷ 매출 × 365")),
        ),
        computed_row(
            b,
            "dio",
            "DIO",
            "재고 회전일수",
            Unit::Days,
            1,
            &|p| dio(p).map(|at| (at, "기말 재고자산 ÷ 매출원가 × 365")),
        ),
        computed_row(
            b,
            "dpo",
            "DPO",
            "매입채무 회전일수",
            Unit::Days,
            1,
            &|p| dpo(p).map(|at| (at, "기말 매입채무 ÷ 매출원가 × 365")),
        ),
        computed_row(
            b,
            "working_capital_days",
            "WC-DAYS",
            "운전자본 회전일수",
            Unit::Days,
            1,
            &|p| {
                let (sales, stock, pay) = (dso(p)?, dio(p)?, dpo(p)?);
                let sum = sales.and(stock, sales.value + stock.value);
                Ok((sum.and(pay, sum.value - pay.value), "DSO + DIO − DPO"))
            },
        ),
        computed_row(
            b,
            "capex_to_depreciation",
            "CAPEX-DA",
            "설비투자 / 감가상각",
            Unit::Multiple,
            2,
            &|p| {
                let ((capex, _), (da, how)) = (full.capex(p)?, full.da(p)?);
                Ok((quotient(p, "설비투자 / 감가상각", capex, da, 1.0)?, how))
            },
        ),
        {
            let cells = list
                .iter()
                .map(|p| {
                    period_cell(
                        b,
                        p,
                        input,
                        "interest_coverage",
                        "이자보상배율",
                        Unit::Multiple,
                        1,
                    )
                })
                .collect();
            row("interest_coverage", "이자보상배율", cells)
        },
        {
            let cells = list
                .iter()
                .map(|p| period_cell(b, p, input, "debt_ratio_pct", "부채비율", Unit::Pct, 1))
                .collect();
            row("debt_ratio", "부채비율", cells)
        },
        {
            let cells = list
                .iter()
                .map(|p| period_cell(b, p, input, "current_ratio_pct", "유동비율", Unit::Pct, 1))
                .collect();
            row("current_ratio", "유동비율", cells)
        },
        computed_row(
            b,
            "net_debt_to_ebitda",
            "NETDEBT-EBITDA",
            "순차입금 / EBITDA",
            Unit::Multiple,
            2,
            &|p| {
                let net_debt = At::filed(p, "net_debt", "순차입금")?;
                let (ebitda, how) = full.ebitda(p)?;
                Ok((
                    quotient(p, "순차입금 / EBITDA", net_debt, ebitda, 1.0)?,
                    how,
                ))
            },
        ),
        ratio(
            b,
            "roe",
            "ROE",
            "ROE (순이익 / 기말 자본)",
            &|p| amount(p, "net_income"),
            &|p| amount(p, "total_equity"),
            Unit::Pct,
        ),
        computed_row(b, "roic", "ROIC", "ROIC", Unit::Pct, 1, &|p| {
            let op = At::filed(p, "operating_profit", "영업이익")?;
            let tax = At::of(full.need(p, Line::IncomeTax, "법인세")?);
            let pretax = At::of(full.need(p, Line::PretaxIncome, "법인세차감전이익")?);
            if pretax.value <= 0.0 {
                return Err(cause(
                    "NOT_COMPUTABLE",
                    format!(
                        "{} ROIC: 법인세차감전이익 0 이하 — 실효세율 없음",
                        period_label(p)
                    ),
                ));
            }
            let rate = tax.value / pretax.value;
            if !(0.0..=1.0).contains(&rate) {
                return Err(cause(
                    "NOT_COMPUTABLE",
                    format!(
                        "{} ROIC: 실효세율 {:.1}% — 0~100% 밖",
                        period_label(p),
                        rate * 100.0
                    ),
                ));
            }
            let nopat = op.and(tax.and(pretax, 0.0), op.value * (1.0 - rate));
            let equity = At::filed(p, "total_equity", "자본총계")?;
            let cash = At::filed(p, "cash_and_equivalents", "현금성자산")?;
            let debt = debt(p)?;
            let invested = equity.and(debt.and(cash, 0.0), equity.value + debt.value - cash.value);
            if invested.value <= 0.0 {
                return Err(cause(
                    "NOT_COMPUTABLE",
                    format!("{} ROIC: 투하자본 0 이하", period_label(p)),
                ));
            }
            Ok((
                quotient(p, "ROIC", nopat, invested, 100.0)?,
                "영업이익 × (1 − 실효세율) ÷ (자본총계 + 이자부 차입금 − 현금성자산)",
            ))
        }),
    ];
    b.table(table(
        "earnings_quality",
        "statements",
        "이익의 질 · 재무 체력",
        &INPUTS,
        columns,
        quality,
        Some(
            "발생액 비율 = (순이익 − 영업현금흐름) / 자산총계 · ROE = 순이익 / 기말 자본총계 · \
             회전일수 = 기말 잔액 ÷ (매출, 매출원가) × 365 · ROIC = 영업이익 × (1 − 실효세율) ÷ \
             (자본총계 + 이자부 차입금 − 현금성자산)"
                .into(),
        ),
    ));
}
