//! Section `statements` (재무제표 요약): the income statement, the balance sheet, the cash flow
//! statement and the quality of earnings, five fiscal years (layout `income_statement`,
//! `balance_sheet`, `cash_flow`, `earnings_quality`).
//!
//! The filed periods (`financials_annual`) carry the headline lines; every other line is the
//! full statements' (`statements.v1`, N1) and is blank with that cause until it is produced —
//! the same fact never computed twice: a line the earnings section already states (revenue,
//! operating profit, net income) is cited by its id.

use stock_analysis::report::contract::{Cause, Row, Unit};
use stock_analysis::staging::PeriodRow;

use super::{
    amount, annual, computed_cell, currency, period_available_ns, period_cell, period_label,
};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, Num, cause, row, table};

const INPUTS: [&str; 2] = ["statements", "financials_annual"];

/// Why a line the filed periods do not carry is blank.
fn n1(label: &str) -> Cause {
    cause(
        "STATEMENT_LINE_NOT_PRODUCED",
        format!("{label} — 재무 전 계정(statements.v1, N1)이 아직 없음"),
    )
}

pub(super) fn fill(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
    b.missing(
        "statements",
        "STATEMENTS_NOT_PRODUCED",
        "재무 전 계정(statements.v1, N1)이 아직 생산되지 않음 — 공시 핵심 계정만",
    );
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
    let missing = |rid: &str, label: &str| -> Row {
        row(rid, label, list.iter().map(|_| Err(n1(label))).collect())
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
                    grade: stock_analysis::report::contract::Grade::A,
                    source: "공시 재무에서 코드 계산".into(),
                    available_ns: period_available_ns(p),
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned()))
            })
            .collect();
        row(rid, label, cells)
    };
    let need = |p: &PeriodRow, field: &str, label: &str| {
        amount(p, field).ok_or_else(|| {
            cause(
                "FIELD_NOT_FILED",
                format!("{} {label} 없음", period_label(p)),
            )
        })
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
        missing("cost_of_sales", "매출원가"),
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
        missing("sga", "판매비와관리비"),
        filed(b, "operating_profit", "operating_profit", "영업이익"),
        missing("interest_expense", "이자비용"),
        missing("pretax_income", "법인세차감전이익"),
        missing("income_tax", "법인세"),
        filed(b, "net_income", "net_income", "당기순이익"),
        missing("net_income_controlling", "지배주주 순이익"),
        missing("depreciation", "감가상각비"),
        missing("ebitda", "EBITDA"),
    ];
    b.table(table(
        "income_statement",
        "statements",
        "손익계산서",
        &INPUTS,
        columns.clone(),
        income,
        Some("매출총이익 = 매출 × 매출총이익률(공시) · 나머지 빈 줄은 재무 전 계정(N1) 뒤".into()),
    ));

    // Balance sheet.
    let balance = vec![
        filed(
            b,
            "cash_and_equivalents",
            "cash_and_equivalents",
            "현금성자산",
        ),
        missing("receivables", "매출채권"),
        missing("inventory", "재고자산"),
        missing("current_assets", "유동자산"),
        missing("ppe", "유형자산"),
        missing("intangibles", "무형자산"),
        filed(b, "total_assets", "total_assets", "자산총계"),
        missing("payables", "매입채무"),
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
            &|p| {
                borrowings(
                    p,
                    &[
                        "short_term_borrowings",
                        "bonds_payable",
                        "long_term_borrowings",
                    ],
                )
            },
        ),
        filed(b, "total_liabilities", "total_liabilities", "부채총계"),
        filed(b, "total_equity", "total_equity", "자본총계"),
        missing("equity_controlling", "지배주주 자본"),
        filed(b, "net_debt", "net_debt", "순차입금"),
    ];
    b.table(table(
        "balance_sheet",
        "statements",
        "재무상태표",
        &INPUTS,
        columns.clone(),
        balance,
        None,
    ));

    // Cash flow.
    let cash = vec![
        filed(
            b,
            "operating_cash_flow",
            "operating_cash_flow",
            "영업활동 현금흐름",
        ),
        derived(
            b,
            "capex",
            "설비투자",
            "영업현금흐름 − FCF",
            &|p| {
                Ok(need(p, "operating_cash_flow", "영업현금흐름")?
                    - need(p, "free_cash_flow", "FCF")?)
            },
        ),
        filed(b, "free_cash_flow", "free_cash_flow", "잉여현금흐름 (FCF)"),
        missing("investing_cash_flow", "투자활동 현금흐름"),
        missing("financing_cash_flow", "재무활동 현금흐름"),
        missing("dividends_paid", "배당금 지급"),
        missing("buybacks", "자기주식 취득"),
        missing("net_borrowing", "차입 순증감"),
    ];
    b.table(table(
        "cash_flow",
        "statements",
        "현금흐름표",
        &INPUTS,
        columns.clone(),
        cash,
        Some("설비투자 = 영업현금흐름 − FCF(공시)".into()),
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
        missing("dso", "매출채권 회전일수"),
        missing("dio", "재고 회전일수"),
        missing("dpo", "매입채무 회전일수"),
        missing("working_capital_days", "운전자본 회전일수"),
        missing("capex_to_depreciation", "설비투자 / 감가상각"),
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
        missing("net_debt_to_ebitda", "순차입금 / EBITDA"),
        ratio(
            b,
            "roe",
            "ROE",
            "ROE (순이익 / 기말 자본)",
            &|p| amount(p, "net_income"),
            &|p| amount(p, "total_equity"),
            Unit::Pct,
        ),
        missing("roic", "ROIC"),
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
             회전일수·ROIC·EBITDA 배수는 재무 전 계정(N1) 뒤"
                .into(),
        ),
    ));
}
