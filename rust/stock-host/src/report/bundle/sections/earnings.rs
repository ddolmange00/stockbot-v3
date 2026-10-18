//! Section `earnings` (실적): the annual and quarterly results with their margins and growth,
//! the consensus and how it moved, the surprises (layout `earnings_annual`,
//! `earnings_quarterly`, `consensus_revisions`, `earnings_surprises`).
//!
//! The quarters are the filed periods' and, for a fiscal year whose fourth quarter no filed period
//! states (none does — the filings carry the year and the first three quarters), that quarter of
//! the full statements (`statements.v1`, RPT-N1: the year less its nine months, `DERIVED_3M`) —
//! revenue, operating profit, net income and their year-on-year change against the year before's
//! fourth quarter. A fourth quarter's EPS is not filed and not derived (the year's and the nine
//! months' share counts differ). The columns run in period order (by the period's end, the fiscal
//! month's: a fiscal year not ending in December labels its quarters by the calendar year they
//! end in).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde_json::Value;
use stock_analysis::consensus::{self as consensus_rows, Kind as ConsensusKind};
use stock_analysis::fiscal_calendar::period_end;
use stock_analysis::report::contract::{Cause, Grade, Row, Unit};
use stock_analysis::staging::PeriodRow;
use stock_analysis::statements::{self, Basis as Covers, Line, Scope, StatementRow};
use stock_lake::analysis_schema::PERIOD_NUMBER_COLUMNS;

use super::{
    amount, annual, computed_cell, currency, doc_array, doc_at, doc_number, fiscal_month, num_of,
    period_cell, period_label, price_decimals, prior_year, quarters, str_of, unnumbered_quarters,
};
use crate::report::bundle::sources::{Sources, statements_cutoff_day};
use crate::report::bundle::{Builder, Num, cause, row, table};

/// The consensus estimates by fiscal year and their revision history are `consensus.v1` (N3).
const ESTIMATES_NOT_PRODUCED: &str = "CONSENSUS_ESTIMATES_NOT_PRODUCED";
const HISTORY_NOT_PRODUCED: &str = "CONSENSUS_HISTORY_NOT_PRODUCED";

pub(super) fn fill(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
    results(b, s, periods);
    consensus(b, s, periods);
    surprises(b, s);
}

/// A statements quarter of a consensus quarter: its end within this many days (a 52/53-week
/// quarter ends days off its calendar month end).
const QUARTER_END_SLACK_DAYS: i32 = 7;

/// Whether a statements row is a quarter of `scope` ending within [`QUARTER_END_SLACK_DAYS`] of
/// `end`.
fn near(row: &StatementRow, scope: Scope, end: i32) -> bool {
    row.scope == scope
        && row.fiscal_quarter.is_some()
        && (row.period_end - end).abs() <= QUARTER_END_SLACK_DAYS
}

/// The quarters' surprises (`consensus.v1` SURPRISE rows, N3), the latest eight a reader at the
/// bundle's instant sees, newest first: the EPS as reported, the estimate it is measured against
/// and the surprise over it (Finnhub's), the quarter's operating profit from the full statements
/// (no source states its consensus), and the day the quarter's report was received (SEC 10-Q /
/// 10-K — the earnings release, an 8-K, may come days before).
fn surprises(b: &mut Builder, s: &Sources) {
    let mut t = table(
        "earnings_surprises",
        "earnings",
        "실적 서프라이즈 (분기)",
        &["consensus", "financials_quarterly"],
        surprise_columns(),
        Vec::new(),
        None,
    );
    let not_produced = || {
        cause(
            "SURPRISE_NOT_PRODUCED",
            match s.market {
                stock_domain::market::MarketId::Us => {
                    "이 종목의 분기 서프라이즈 없음 — Finnhub 실적 읽기(stock-filings finnhub-earnings, 7일 순환) 전"
                }
                _ => {
                    "국장 발표 직전 컨센서스 대비 분기 실적(consensus.v1, N3 — KIS 추정실적)이 아직 없음"
                }
            },
        )
    };
    let Ok(rows) = &s.consensus else {
        t.blank = Some(not_produced());
        b.table(t);
        return;
    };
    let seen: Vec<&consensus_rows::ConsensusRow> = consensus_rows::as_of(rows, s.as_of_ns)
        .into_iter()
        .filter(|row| row.kind == ConsensusKind::Surprise && row.metric == "eps")
        .collect();
    let mut ends: Vec<i32> = seen.iter().filter_map(|row| row.period_end).collect();
    ends.sort_unstable_by(|a, b| b.cmp(a));
    ends.dedup();
    ends.truncate(8);
    if ends.is_empty() {
        t.blank = Some(not_produced());
        b.table(t);
        return;
    }
    let unit = currency(s.market);
    let statement_rows: Vec<&StatementRow> = match &s.statements {
        Ok(rows) => statements::as_of(rows, statements_cutoff_day(s.as_of_ns)),
        Err(_) => Vec::new(),
    };
    let scope = stock_analysis::valuation::statements_scope(s.market.code(), &statement_rows);
    let mut out = Vec::new();
    for end in ends {
        let key = stock_analysis::time::date_label(end);
        let stat = |name: &str| {
            seen.iter()
                .copied()
                .find(|row| row.period_end == Some(end) && row.stat == name)
        };
        let filed = statement_rows
            .iter()
            .filter(|row| near(row, scope, end) && row.basis != Covers::Derived3m)
            .map(|row| row.available_date)
            .min();
        let announced = match filed {
            Some(day) => b
                .text(
                    format!("SUR-{key}-FILED"),
                    "financials_quarterly",
                    "분기 보고서 접수일 (실적 발표보다 늦을 수 있음)".to_owned(),
                    &stock_analysis::time::date_label(day),
                    Unit::Date,
                    Grade::A,
                    match s.market {
                        stock_domain::market::MarketId::Us => "SEC 10-Q·10-K 접수 (statements.v1)",
                        _ => "DART 분기·사업보고서 접수 (statements.v1)",
                    }
                    .to_owned(),
                    None,
                    i64::from(day) * 86_400_000_000_000,
                )
                .ok_or_else(|| cause("NOT_COMPUTABLE", "분기 보고서 접수일")),
            None => Err(cause(
                "NOT_STATED",
                "이 분기의 보고서 접수일 — 재무 전 계정에 이 분기 행 없음",
            )),
        };
        let operating = statement_rows
            .iter()
            .filter(|row| {
                near(row, scope, end)
                    && row.line == Line::OperatingProfit
                    && row.basis.is_three_months()
            })
            .max_by_key(|row| row.available_date)
            .copied();
        let operating_cell = match operating {
            Some(row) => b
                .number(Num {
                    id: format!("SUR-{key}-OP"),
                    input: "financials_quarterly",
                    label: format!("영업이익 ({key} 종료 분기, 3개월)"),
                    value: row.value,
                    unit,
                    decimals: 0,
                    grade: Grade::A,
                    source: "재무 전 계정 (statements.v1)".into(),
                    available_ns: i64::from(row.available_date) * 86_400_000_000_000,
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", "영업이익")),
            None => Err(cause(
                "NOT_STATED",
                "이 분기의 영업이익 — 재무 전 계정에 이 분기 행 없음",
            )),
        };
        let no_consensus = || {
            Err(cause(
                "CONSENSUS_METRIC_NOT_STATED",
                "영업이익 컨센서스 — 분기 서프라이즈 원천(Finnhub)은 EPS 만",
            ))
        };
        let eps = |b: &mut Builder, name: &str, col: &str, label: &str, pct: bool| match stat(name)
            .and_then(|row| row.value.map(|v| (row, v)))
        {
            Some((row, value)) => b
                .number(Num {
                    id: format!("SUR-{key}-{col}"),
                    input: "consensus",
                    label: format!("{label} ({key} 종료 분기)"),
                    value,
                    unit: if pct { Unit::Pct } else { unit },
                    decimals: if pct { 1 } else { price_decimals(s.market) },
                    grade: Grade::B,
                    source: "Finnhub /stock/earnings".into(),
                    available_ns: row.available_at_ns,
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned())),
            None => Err(cause(
                "NOT_STATED",
                format!("{label} — 원천이 이 분기에 내지 않음"),
            )),
        };
        let cells = vec![
            announced,
            operating_cell,
            no_consensus(),
            no_consensus(),
            eps(b, "ACTUAL", "EPS", "EPS 실적", false),
            eps(b, "ESTIMATE", "EPS-EST", "EPS 컨센서스", false),
            eps(b, "SURPRISE_PCT", "EPS-SUR", "EPS 서프라이즈", true),
        ];
        out.push(row(&key, &format!("{key} 종료 분기"), cells));
    }
    t.rows = out;
    b.table(t);
}

fn surprise_columns() -> Vec<(String, String)> {
    [
        ("announced_on", "발표일"),
        ("operating_profit", "영업이익 실적"),
        ("operating_profit_consensus", "영업이익 컨센서스"),
        ("operating_profit_surprise", "영업이익 서프라이즈"),
        ("eps", "EPS 실적"),
        ("eps_consensus", "EPS 컨센서스"),
        ("eps_surprise", "EPS 서프라이즈"),
    ]
    .iter()
    .map(|(id, label)| ((*id).to_owned(), (*label).to_owned()))
    .collect()
}

/// The annual (5) and quarterly (8) results.
/// The source of a fourth quarter made from the full statements (module doc).
const Q4_SOURCE: &str = "statements.v1";

/// The filed periods and the fourth quarters of the full statements no filed period states (module
/// doc), as quarterly periods of revenue, operating profit, net income and their YoY.
fn with_fourth_quarters(s: &Sources, periods: &[PeriodRow]) -> Vec<PeriodRow> {
    let mut out = periods.to_vec();
    let Ok(rows) = &s.statements else {
        return out;
    };
    let seen = statements::as_of(rows, statements_cutoff_day(s.as_of_ns));
    let quarterly: Vec<&PeriodRow> = periods
        .iter()
        .filter(|p| p.period_type == "QUARTERLY")
        .collect();
    let scope = match s.market {
        stock_domain::market::MarketId::Us => Scope::UsGaap,
        _ if quarterly
            .iter()
            .any(|p| p.statement_scope == "CONSOLIDATED")
            || quarterly.is_empty() =>
        {
            Scope::Cfs
        }
        _ => Scope::Ofs,
    };
    let q4 = |year: i32, line: Line| {
        seen.iter().copied().find(|row| {
            row.line == line
                && row.scope == scope
                && row.basis == Covers::Derived3m
                && row.fiscal_quarter == Some(4)
                && row.fiscal_year == year
        })
    };
    let mut years: Vec<i32> = seen
        .iter()
        .filter(|row| {
            row.basis == Covers::Derived3m && row.fiscal_quarter == Some(4) && row.scope == scope
        })
        .map(|row| row.fiscal_year)
        .collect();
    years.sort_unstable();
    years.dedup();
    let index = |name: &str| PERIOD_NUMBER_COLUMNS.iter().position(|c| *c == name);
    for year in years {
        if quarterly
            .iter()
            .any(|p| p.fiscal_year == year && p.fiscal_quarter == Some(4))
        {
            continue;
        }
        let lines = [
            ("revenue", Line::Revenue, "revenue_yoy_pct"),
            (
                "operating_profit",
                Line::OperatingProfit,
                "operating_profit_yoy_pct",
            ),
            ("net_income", Line::NetIncome, ""),
        ];
        let found: Vec<_> = lines
            .iter()
            .filter_map(|(_, line, _)| q4(year, *line))
            .collect();
        let Some(first) = found.first() else {
            continue;
        };
        let mut numbers: Vec<Option<f64>> = vec![None; PERIOD_NUMBER_COLUMNS.len()];
        for (field, line, yoy) in lines {
            let Some(now) = q4(year, line) else {
                continue;
            };
            if let Some(i) = index(field) {
                numbers[i] = Some(now.value);
            }
            if let (Some(i), Some(before)) = (index(yoy), q4(year - 1, line))
                && before.value > 0.0
            {
                numbers[i] = Some((now.value / before.value - 1.0) * 100.0);
            }
        }
        let currency = first.currency.clone();
        out.push(PeriodRow {
            instrument_id: s.symbol.clone(),
            market: s.market.code().to_owned(),
            period: format!("{year}Q4"),
            period_type: "QUARTERLY".to_owned(),
            fiscal_year: year,
            fiscal_quarter: Some(4),
            statement_scope: if scope == Scope::Ofs {
                "SEPARATE"
            } else {
                "CONSOLIDATED"
            }
            .to_owned(),
            currency,
            unit: 1,
            income_basis: Some("QUARTER_3M".to_owned()),
            cash_flow_basis: None,
            flow_receipt: None,
            cash_flow_derivation: None,
            coverage: found.len() as f64 / 3.0,
            proxy_fields: Vec::new(),
            numbers,
            source_id: Q4_SOURCE.to_owned(),
            source_revision: format!(
                "4분기 = 연간 − 3분기 누적 ({})",
                first
                    .derivation
                    .as_deref()
                    .unwrap_or(&first.source_revision)
            ),
            available_date: found.iter().map(|row| row.available_date).max(),
            ingested_at_ns: 0,
            quality: "HEALTHY".to_owned(),
            revision: 0,
        });
    }
    out
}

/// The last `n` quarters in period order: by the period's end at the fiscal month (else the
/// labels' order).
fn quarters_in_order<'a>(s: &Sources, periods: &'a [PeriodRow], n: usize) -> Vec<&'a PeriodRow> {
    let month = fiscal_month(s);
    let mut out = quarters(periods, usize::MAX);
    out.sort_by_key(|p| {
        let end =
            month.and_then(|m| period_end(s.market.code(), p.fiscal_year, p.fiscal_quarter, m));
        (end, p.fiscal_year, p.fiscal_quarter)
    });
    let from = out.len().saturating_sub(n);
    out.split_off(from)
}

fn results(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
    let extended = with_fourth_quarters(s, periods);
    let periods = extended.as_slice();
    let unit = currency(s.market);
    for (input, list, title, id) in [
        (
            "financials_annual",
            annual(periods, 5),
            "연간 실적과 전망",
            "earnings_annual",
        ),
        (
            "financials_quarterly",
            quarters_in_order(s, periods, 8),
            "분기 실적",
            "earnings_quarterly",
        ),
    ] {
        if list.is_empty() {
            b.missing(input, "PERIODS_MISSING", "공시 재무 기간이 없음");
            continue;
        }
        b.ok(input);
        let columns: Vec<(String, String)> = list
            .iter()
            .map(|p| (period_label(p), period_label(p)))
            .collect();
        let mut rows: Vec<Row> = Vec::new();
        for (field, label) in [
            ("revenue", "매출"),
            ("operating_profit", "영업이익"),
            ("net_income", "순이익"),
        ] {
            let cells = list
                .iter()
                .map(|p| period_cell(b, p, input, field, label, unit, 0))
                .collect();
            rows.push(row(field, label, cells));
        }
        let eps = list
            .iter()
            .map(|p| {
                if p.source_id == Q4_SOURCE {
                    return Err(cause(
                        "Q4_EPS_NOT_FILED",
                        format!(
                            "{} EPS — 4분기 EPS 는 공시되지 않고, 연간과 3분기 누적의 주식수가 달라 빼서 만들지 않음",
                            period_label(p)
                        ),
                    ));
                }
                period_cell(b, p, input, "eps", "EPS", unit, price_decimals(s.market))
            })
            .collect();
        rows.push(row("eps", "EPS", eps));
        for (rid, id_part, label, numerator) in [
            ("opm", "OPM", "영업이익률", "operating_profit"),
            ("npm", "NPM", "순이익률", "net_income"),
        ] {
            let cells = list
                .iter()
                .map(|p| {
                    if input == "financials_quarterly" && !super::is_3m(p) {
                        return Err(cause("PERIOD_BASIS_NOT_3M", "3개월 손익이 아님"));
                    }
                    computed_cell(
                        b,
                        p,
                        input,
                        id_part,
                        label,
                        amount(p, numerator),
                        amount(p, "revenue"),
                        Unit::Pct,
                    )
                })
                .collect();
            rows.push(row(rid, label, cells));
        }
        for (rid, field, label) in [
            ("revenue_yoy", "revenue_yoy_pct", "매출 YoY"),
            (
                "operating_profit_yoy",
                "operating_profit_yoy_pct",
                "영업이익 YoY",
            ),
        ] {
            let cells = list
                .iter()
                .map(|p| {
                    period_cell(
                        b,
                        p,
                        input,
                        field,
                        &yoy_label(p, field, label),
                        Unit::Pct,
                        1,
                    )
                })
                .collect();
            rows.push(row(rid, label, cells));
        }
        let eps_yoy = list
            .iter()
            .map(|p| {
                if input == "financials_quarterly" && !super::is_3m(p) {
                    return Err(cause("PERIOD_BASIS_NOT_3M", "3개월 손익이 아님"));
                }
                let before = prior_year(periods, p).ok_or_else(|| {
                    cause(
                        "PRIOR_PERIOD_MISSING",
                        format!("{} 의 1년 전 기간이 없음", period_label(p)),
                    )
                })?;
                if input == "financials_quarterly" && !super::is_3m(before) {
                    return Err(cause(
                        "PERIOD_BASIS_NOT_3M",
                        format!("{} 의 1년 전 분기 손익이 3개월이 아님", period_label(p)),
                    ));
                }
                let (Some(now), Some(then)) = (p.number("eps"), before.number("eps")) else {
                    return Err(cause(
                        "FIELD_NOT_FILED",
                        format!("{} 또는 1년 전 EPS 없음", period_label(p)),
                    ));
                };
                if then <= 0.0 {
                    return Err(cause(
                        "NON_POSITIVE_BASE",
                        format!("1년 전 EPS 가 0 이하({then}) — 증가율 없음"),
                    ));
                }
                b.number(Num {
                    id: format!("FIN-{}-EPS_YOY", period_label(p)),
                    input,
                    label: format!("{} EPS YoY", period_label(p)),
                    value: (now / then - 1.0) * 100.0,
                    unit: Unit::Pct,
                    decimals: 1,
                    grade: Grade::A,
                    source: "공시 재무에서 코드 계산".into(),
                    available_ns: p.available_ns(),
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", "EPS YoY"))
            })
            .collect();
        rows.push(row("eps_yoy", "EPS YoY", eps_yoy));
        let mut note = "공시 재무(연결 우선), 금액은 기본 통화 단위로 환산, 비율은 코드 계산 · \
                        전망(E) 열은 연도별 컨센서스(consensus.v1, N3) 뒤"
            .to_owned();
        if input == "financials_quarterly" && list.iter().any(|p| p.source_id == Q4_SOURCE) {
            note.push_str(
                " · 4분기 = 재무 전 계정의 연간 − 3분기 누적(3개월, 같은 회계연도 보고서끼리) — 4분기 EPS 없음",
            );
        }
        let unnumbered = unnumbered_quarters(periods);
        if input == "financials_quarterly" && unnumbered > 0 {
            note.push_str(&format!(
                " · 분기 번호 없는 분기 행 {unnumbered}개 제외(기간 계약 위반)"
            ));
        }
        b.table(table(
            id,
            "earnings",
            title,
            &[input, "consensus"],
            columns,
            rows,
            Some(note),
        ));
    }
}

/// A YoY's label: a comparison over a 52/53-week fiscal calendar says so, with both years'
/// lengths (the SEC receipt's `FISCAL_CALENDAR_PRIOR_YEAR`, rule v3 — G9).
fn yoy_label(p: &PeriodRow, field: &str, label: &str) -> String {
    let (Some(receipt), Some(name)) = (&p.flow_receipt, field.strip_suffix("_yoy_pct")) else {
        return label.to_owned();
    };
    let receipt = receipt.value();
    if receipt["derived_fields"][field]["method"] != "FISCAL_CALENDAR_PRIOR_YEAR" {
        return label.to_owned();
    }
    let days = |side: &Value| -> Option<i64> {
        let day = |key: &str| -> Option<NaiveDate> {
            NaiveDate::parse_from_str(side[key].as_str()?, "%Y-%m-%d").ok()
        };
        Some((day("end")? - day("start")?).num_days() + 1)
    };
    match (
        days(&receipt["fields"][name]),
        days(&receipt["prior_year_fields"][name]),
    ) {
        (Some(now), Some(then)) => {
            format!("{label} (52·53주 회계연도 — 올해 {now}일 · 전년 {then}일)")
        }
        _ => format!("{label} (52·53주 회계연도)"),
    }
}

/// A consensus observation this far back from the bundle's day stands for the day asked
/// (a source observes on its own days).
const OBSERVED_WITHIN_DAYS: i32 = 10;

/// The fiscal-year estimates' rows (`consensus.v1`, N3): of `metric`, the fiscal year `ahead`
/// years after the latest filed one (0 = the year in progress, the first fiscal year ending a
/// month or more after it — a 52/53-week end beside its month end is the same year), its
/// estimate now, a week, a month and three months before and the change over the month. A
/// consensus average (US, `AVERAGE`) is the latest observation at most [`OBSERVED_WITHIN_DAYS`]
/// before the day asked; a dated single estimate (KR KIS, `VALUE`) the latest made in the
/// [`RECENCY_DAYS`] up to it — it stands until the next.
fn estimate_cells(
    b: &mut Builder,
    s: &Sources,
    periods: &[PeriodRow],
    (rid, label, metric, ahead): (&str, &str, &str, usize),
) -> Vec<Result<String, Cause>> {
    let rows = match &s.consensus {
        Ok(rows) => rows,
        Err(why) => return (0..5).map(|_| Err(why.clone())).collect(),
    };
    let seen: Vec<&consensus_rows::ConsensusRow> = consensus_rows::as_of(rows, s.as_of_ns)
        .into_iter()
        .filter(|row| {
            row.kind == ConsensusKind::Estimate && row.period_kind.as_deref() == Some("FY")
        })
        .collect();
    let of_metric: Vec<&consensus_rows::ConsensusRow> = seen
        .iter()
        .copied()
        .filter(|row| row.metric == metric)
        .collect();
    if of_metric.is_empty() {
        let why = if seen.is_empty() {
            cause(
                ESTIMATES_NOT_PRODUCED,
                match s.market {
                    stock_domain::market::MarketId::Kr => format!(
                        "{label} — 연도별 전망치 없음 (KIS 종목추정실적은 약 200종목만 다루고, 추정 연도 표지를 남긴 수집부터 씀)"
                    ),
                    _ => format!("{label} — 연도별 전망치 없음"),
                },
            )
        } else {
            cause(
                "CONSENSUS_METRIC_NOT_STATED",
                format!("{label} — 컨센서스 원천이 이 항목을 내지 않음"),
            )
        };
        return (0..5).map(|_| Err(why.clone())).collect();
    }
    let day = i32::try_from(s.as_of_ns.div_euclid(86_400_000_000_000)).unwrap_or(i32::MAX);
    let filed_end = fiscal_month(s).and_then(|month| {
        annual(periods, 1)
            .last()
            .and_then(|p| period_end(s.market.code(), p.fiscal_year, None, month))
            .map(stock_analysis::time::date32)
    });
    let mut years: Vec<i32> = of_metric.iter().filter_map(|row| row.period_end).collect();
    years.sort_unstable();
    years.dedup();
    let ahead_years: Vec<i32> = years
        .into_iter()
        .filter(|end| filed_end.map_or(*end >= day, |filed| *end > filed + 31))
        .collect();
    let Some(target) = ahead_years.get(ahead).copied() else {
        let why = cause(
            "CONSENSUS_PERIOD_NOT_STATED",
            format!("{label} — 이 회계연도의 전망치가 원천에 없음"),
        );
        return (0..5).map(|_| Err(why.clone())).collect();
    };
    let unit = currency(s.market);
    let decimals = if metric == "eps" {
        price_decimals(s.market)
    } else {
        0
    };
    let mut values: Vec<Option<f64>> = Vec::new();
    let mut cells = Vec::new();
    for (col, back) in [("NOW", 0), ("W1", 7), ("M1", 30), ("M3", 90)] {
        let asked = day - back;
        let found = of_metric
            .iter()
            .copied()
            .filter(|row| {
                row.period_end == Some(target)
                    && row.observed_on <= asked
                    && match row.stat.as_str() {
                        "AVERAGE" => row.observed_on >= asked - OBSERVED_WITHIN_DAYS,
                        "VALUE" => row.observed_on >= asked - RECENCY_DAYS,
                        _ => false,
                    }
            })
            .max_by_key(|row| row.observed_on);
        values.push(found.and_then(|row| row.value));
        let cell = match found.and_then(|row| row.value.map(|v| (row, v))) {
            Some((row, value)) => {
                let analysts = of_metric
                    .iter()
                    .find(|r| {
                        r.period_end == Some(target)
                            && r.stat == "COUNT"
                            && r.observed_on == row.observed_on
                    })
                    .and_then(|r| r.value);
                let observed = stock_analysis::time::date_label(row.observed_on);
                let period = stock_analysis::time::date_label(target);
                b.number(Num {
                    id: format!("CON-{}-{col}", rid.to_ascii_uppercase()),
                    input: "consensus",
                    label: match (row.stat.as_str(), analysts) {
                        ("VALUE", _) => {
                            format!("{label} ({period} 종료 회계연도 · 단일 추정 · {observed} 작성)")
                        }
                        (_, Some(n)) => format!(
                            "{label} ({period} 종료 회계연도 · 평균 · {observed} 관찰 · 애널리스트 {n}명)"
                        ),
                        (_, None) => {
                            format!("{label} ({period} 종료 회계연도 · 평균 · {observed} 관찰)")
                        }
                    },
                    value,
                    unit,
                    decimals,
                    grade: Grade::B,
                    source: match row.source_id.as_str() {
                        consensus_rows::alpha_vantage::SOURCE => {
                            "Alpha Vantage EARNINGS_ESTIMATES (애널리스트 평균)".to_owned()
                        }
                        consensus_rows::kis_estimates::SOURCE => {
                            "KIS 종목추정실적 (단일 추정 — 컨센서스 평균 아님)".to_owned()
                        }
                        other => other.to_owned(),
                    },
                    available_ns: row.available_at_ns,
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned()))
            }
            None => Err(cause(
                "CONSENSUS_NOT_OBSERVED",
                format!(
                    "{label} — {}의 {}",
                    if back == 0 {
                        "오늘".to_owned()
                    } else {
                        format!("{back}일 전")
                    },
                    if of_metric.iter().any(|row| row.stat == "VALUE") {
                        format!("추정 없음 (그날까지 {RECENCY_DAYS}일 안에 작성된 것)")
                    } else {
                        format!("관찰 없음 (그날 이전 {OBSERVED_WITHIN_DAYS}일 안)")
                    }
                ),
            )),
        };
        cells.push(cell);
    }
    cells.push(match (values[0], values[2]) {
        (Some(now), Some(before)) if before > 0.0 => b
            .number(Num {
                id: format!("CON-{}-CHG-M1", rid.to_ascii_uppercase()),
                input: "consensus",
                label: format!("{label} 1개월 변화율"),
                value: (now / before - 1.0) * 100.0,
                unit: Unit::Pct,
                decimals: 1,
                grade: Grade::A,
                source: "코드 계산 (현재 ÷ 1개월 전 − 1)".into(),
                available_ns: s.as_of_ns.min(
                    of_metric
                        .iter()
                        .map(|row| row.available_at_ns)
                        .max()
                        .unwrap_or(s.as_of_ns),
                ),
            })
            .ok_or_else(|| cause("NOT_COMPUTABLE", format!("{label} 1개월 변화율"))),
        (Some(_), Some(_)) => Err(cause(
            "NOT_APPLICABLE",
            format!("{label} — 1개월 전 값이 0 이하라 변화율을 쓰지 않음"),
        )),
        _ => Err(cause(
            "CONSENSUS_NOT_OBSERVED",
            format!("{label} — 현재 또는 1개월 전 관찰이 없어 변화율 없음"),
        )),
    });
    cells
}

/// The consensus and its history (N3): the fiscal years' estimates; the target prices, the
/// firms and the opinion counts — KR from the kept KIS opinions (`consensus.v1` TARGET), US the
/// stored analysis's targets and the provider's monthly counts.
fn consensus(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
    let unit = currency(s.market);
    let Ok(doc) = &s.doc else {
        b.missing("consensus", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    let at = doc_at(s);
    let mut rows = Vec::new();
    let mut known = 0;
    for spec in [
        ("revenue_fy1", "올해 매출 전망", "revenue", 0),
        (
            "operating_profit_fy1",
            "올해 영업이익 전망",
            "operating_profit",
            0,
        ),
        ("eps_fy1", "올해 EPS 전망", "eps", 0),
        ("eps_fy2", "내년 EPS 전망", "eps", 1),
    ] {
        let cells = estimate_cells(b, s, periods, spec);
        known += usize::from(cells[0].is_ok());
        rows.push(row(spec.0, spec.1, cells));
    }
    // The targets, the firms and the opinion counts: where the KR opinions are kept
    // (consensus.v1 TARGET), every column from each firm's latest opinion of the
    // [`RECENCY_DAYS`] up to that column's day (by the day it was issued); else the stored
    // analysis's now, without history.
    let day = i32::try_from(s.as_of_ns.div_euclid(86_400_000_000_000)).unwrap_or(i32::MAX);
    let kept: Vec<&consensus_rows::ConsensusRow> = match &s.consensus {
        Ok(rows) => consensus_rows::as_of(rows, s.as_of_ns)
            .into_iter()
            .filter(|row| row.kind == ConsensusKind::Target)
            .collect(),
        Err(_) => Vec::new(),
    };
    let on: Vec<KeptDay> = COLUMNS
        .iter()
        .map(|(_, back)| kept_on(&kept, day - back))
        .collect();
    let not_a_rate = || Err(cause("NOT_APPLICABLE", "의견 수에는 변화율을 쓰지 않음"));
    for (rid, key, label) in [
        ("target_price_avg", "target_price_avg", "목표가 평균"),
        ("target_price_high", "target_price_high", "목표가 최고"),
        ("target_price_low", "target_price_low", "목표가 최저"),
        ("firms", "target_firm_count", "목표가 제시 증권사 수"),
    ] {
        let count = rid == "firms";
        let row_label = if count { "증권사 수" } else { label };
        if kept.is_empty() {
            let now = doc_number(doc, &["consensus", key])
                .or_else(|| doc_number(doc, &["consensus", "firm_count"]).filter(|_| count))
                .and_then(|v| {
                    b.number(Num {
                        id: format!("CON-{}-NOW", rid.to_ascii_uppercase()),
                        input: "consensus",
                        label: label.into(),
                        value: v,
                        unit: if count { Unit::Count } else { unit },
                        decimals: if count { 0 } else { price_decimals(s.market) },
                        grade: Grade::B,
                        source: "증권사 컨센서스 (저장 분석)".into(),
                        available_ns: at,
                    })
                })
                .ok_or_else(|| cause("CONSENSUS_MISSING", format!("{label} 없음")));
            known += usize::from(now.is_ok());
            let mut cells = vec![now];
            cells.extend((0..3).map(|_| target_history(s)));
            cells.push(if count {
                not_a_rate()
            } else {
                target_history(s)
            });
            rows.push(row(rid, row_label, cells));
            continue;
        }
        let mut cells: Vec<Result<String, Cause>> = COLUMNS
            .iter()
            .zip(&on)
            .map(|((col, back), kept_day)| match kept_day.targets {
                Some(targets) => b
                    .number(Num {
                        id: format!("CON-{}-{col}", rid.to_ascii_uppercase()),
                        input: "consensus",
                        label: if count {
                            format!(
                                "{label} ({} 기준 · {RECENCY_DAYS}일 안 증권사별 최근 의견)",
                                stock_analysis::time::date_label(day - back)
                            )
                        } else {
                            format!(
                                "{label} ({} 기준 · 증권사 {}곳의 {RECENCY_DAYS}일 안 최근 목표가)",
                                stock_analysis::time::date_label(day - back),
                                targets.firms
                            )
                        },
                        value: targets.of(rid),
                        unit: if count { Unit::Count } else { unit },
                        decimals: if count { 0 } else { price_decimals(s.market) },
                        grade: Grade::B,
                        source: KEPT_SOURCE.into(),
                        available_ns: kept_day.available_ns,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned())),
                None => Err(cause(
                    "CONSENSUS_NOT_OBSERVED",
                    format!(
                        "{label} — {} 까지 {RECENCY_DAYS}일 안에 목표가를 낸 증권사 없음",
                        stock_analysis::time::date_label(day - back)
                    ),
                )),
            })
            .collect();
        known += usize::from(cells[0].is_ok());
        cells.push(if count {
            not_a_rate()
        } else {
            match (on[0].targets, on[2].targets) {
                (Some(now), Some(before)) if before.of(rid) > 0.0 => b
                    .number(Num {
                        id: format!("CON-{}-CHG-M1", rid.to_ascii_uppercase()),
                        input: "consensus",
                        label: format!("{label} 1개월 변화율"),
                        value: (now.of(rid) / before.of(rid) - 1.0) * 100.0,
                        unit: Unit::Pct,
                        decimals: 1,
                        grade: Grade::A,
                        source: "코드 계산 (현재 ÷ 1개월 전 − 1)".into(),
                        available_ns: on[0].available_ns.max(on[2].available_ns),
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", format!("{label} 1개월 변화율"))),
                _ => Err(cause(
                    "CONSENSUS_NOT_OBSERVED",
                    format!("{label} — 현재 또는 1개월 전 목표가가 없어 변화율 없음"),
                )),
            }
        });
        rows.push(row(rid, row_label, cells));
    }
    // Opinion counts: KR kept = each firm's latest opinion on each column's day (above); US = the
    // provider's monthly recommendation counts (their own history); else each firm's latest
    // opinion in the stored analysis's window.
    let counts = if kept.is_empty() {
        opinion_counts(doc)
    } else {
        Counts::Kept(on.clone())
    };
    for (rid, label) in [
        ("buy", "매수 의견"),
        ("hold", "중립 의견"),
        ("sell", "매도 의견"),
    ] {
        let mut cells = Vec::new();
        for (i, (col, back)) in [("NOW", 0usize), ("W1", usize::MAX), ("M1", 1), ("M3", 3)]
            .into_iter()
            .enumerate()
        {
            let value = match (&counts, back) {
                (Counts::Kept(on), _) => on[i]
                    .opinions
                    .map(|c| {
                        (
                            format!(
                                "{label} ({} 기준 · {RECENCY_DAYS}일 안 증권사별 최근 의견)",
                                stock_analysis::time::date_label(day - COLUMNS[i].1)
                            ),
                            c.of(rid),
                            on[i].available_ns,
                        )
                    })
                    .ok_or_else(|| {
                        cause(
                            "CONSENSUS_NOT_OBSERVED",
                            format!(
                                "{label} — {} 까지 {RECENCY_DAYS}일 안에 의견을 낸 증권사 없음",
                                stock_analysis::time::date_label(day - COLUMNS[i].1)
                            ),
                        )
                    }),
                (_, usize::MAX) => Err(cause(
                    "NOT_APPLICABLE",
                    "의견 수 원천은 주 단위 이력이 없음 (월 단위)",
                )),
                (Counts::Monthly(months), back) => months
                    .get(back)
                    .ok_or_else(|| cause(HISTORY_NOT_PRODUCED, format!("{back}개월 전 집계 없음")))
                    .and_then(|(period, c)| {
                        c.of(rid)
                            .map(|n| (format!("{label} ({period})"), n, at))
                            .ok_or_else(|| {
                                cause(
                                    "REPORT_CONSENSUS_COUNT_NOT_STATED",
                                    format!(
                                        "{label} ({period}) — {}",
                                        c.why.as_deref().unwrap_or("원문에 그 의견 수가 없음")
                                    ),
                                )
                            })
                    }),
                (Counts::Latest(c), 0) => Ok((label.to_owned(), c.of(rid), at)),
                (Counts::Latest(_), _) => Err(cause(
                    HISTORY_NOT_PRODUCED,
                    "증권사 의견의 as-of 이력(consensus.v1, N3)이 아직 없음",
                )),
                (Counts::None(c), _) => Err(c.clone()),
            };
            cells.push(value.and_then(|(text, n, available_ns)| {
                b.number(Num {
                    id: format!("CON-{}-{col}", rid.to_ascii_uppercase()),
                    input: "consensus",
                    label: text,
                    value: n as f64,
                    unit: Unit::Count,
                    decimals: 0,
                    grade: Grade::B,
                    source: match &counts {
                        Counts::Kept(_) => KEPT_SOURCE.into(),
                        Counts::Monthly(_) => "증권사 투자의견 월별 집계 (Finnhub)".into(),
                        _ => "증권사별 최근 투자의견 (저장 분석 opinions)".into(),
                    },
                    available_ns,
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned()))
            }));
        }
        known += usize::from(cells[0].is_ok());
        cells.push(not_a_rate());
        rows.push(row(rid, label, cells));
    }
    if known == 0 {
        b.missing(
            "consensus",
            "CONSENSUS_MISSING",
            "저장 분석에 컨센서스가 없음",
        );
    } else {
        b.ok("consensus");
    }
    b.table(table(
        "consensus_revisions",
        "earnings",
        "컨센서스와 수정 추이",
        &["consensus"],
        vec![
            ("now".into(), "현재".into()),
            ("w1".into(), "1주 전".into()),
            ("m1".into(), "1개월 전".into()),
            ("m3".into(), "3개월 전".into()),
            ("change_m1".into(), "1개월 변화율".into()),
        ],
        rows,
        None,
    ));
}

/// The consensus table's history columns: (cell id suffix, days back).
const COLUMNS: [(&str, i32); 4] = [("NOW", 0), ("W1", 7), ("M1", 30), ("M3", 90)];

/// The days a firm's latest opinion stays current — the stored analysis's rule
/// (`stockbot/shared/contracts/company_analysis.py` `CONSENSUS_TARGET_RECENCY_WINDOW_DAYS`: an
/// older target is a record of its day, not the consensus now).
const RECENCY_DAYS: i32 = 180;

/// The source line of the kept KR opinions' cells.
const KEPT_SOURCE: &str = "KIS 종목투자의견 (증권사별 최근 의견, 발표일 기준)";

/// Why a stored-analysis consensus row has no history column.
fn target_history(s: &Sources) -> Result<String, Cause> {
    Err(cause(
        HISTORY_NOT_PRODUCED,
        match s.market {
            stock_domain::market::MarketId::Kr => {
                "목표가 이력 없음 — KIS 종목투자의견 보관(stock-filings kis-consensus → stock-analysis consensus --market KR) 전"
            }
            _ => "목표가 이력 원천 없음 — 저장 분석의 현재 목표가만 있음",
        },
    ))
}

/// The firms' targets on a day ([`kept_on`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Targets {
    avg: f64,
    high: f64,
    low: f64,
    firms: usize,
}

impl Targets {
    /// The value of a target row (`target_price_*`, `firms`).
    fn of(self, row: &str) -> f64 {
        match row {
            "target_price_high" => self.high,
            "target_price_low" => self.low,
            "firms" => self.firms as f64,
            _ => self.avg,
        }
    }
}

/// The kept opinions on a day.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct KeptDay {
    /// Over the firms whose latest opinion states a target; `None` without one.
    targets: Option<Targets>,
    /// The firms' latest rated opinions; `None` without one.
    opinions: Option<OpinionCount>,
    /// The latest receipt of the opinions read.
    available_ns: i64,
}

/// The kept opinions (`kept` = TARGET rows already available) on `day` (Date32): each firm's
/// latest opinion issued in the [`RECENCY_DAYS`] up to it — the stored analysis's rule, so a
/// firm whose latest opinion has no target counts in no target.
fn kept_on(kept: &[&consensus_rows::ConsensusRow], day: i32) -> KeptDay {
    let mut latest: BTreeMap<&str, &consensus_rows::ConsensusRow> = BTreeMap::new();
    for row in kept {
        let Some(firm) = row.firm.as_deref() else {
            continue;
        };
        if row.observed_on > day || row.observed_on < day - RECENCY_DAYS {
            continue;
        }
        if latest.get(firm).is_none_or(|held| {
            (row.observed_on, row.available_at_ns) > (held.observed_on, held.available_at_ns)
        }) {
            latest.insert(firm, row);
        }
    }
    let values: Vec<f64> = latest.values().filter_map(|row| row.value).collect();
    let mut opinions = OpinionCount::default();
    let mut rated = false;
    for text in latest.values().filter_map(|row| row.text.as_deref()) {
        rated |= opinions.add(text);
    }
    KeptDay {
        targets: (!values.is_empty()).then(|| Targets {
            avg: values.iter().sum::<f64>() / values.len() as f64,
            high: values.iter().copied().fold(f64::MIN, f64::max),
            low: values.iter().copied().fold(f64::MAX, f64::min),
            firms: values.len(),
        }),
        opinions: rated.then_some(opinions),
        available_ns: latest
            .values()
            .map(|row| row.available_at_ns)
            .max()
            .unwrap_or(0),
    }
}

/// Buy / hold / sell counts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct OpinionCount {
    buy: u32,
    hold: u32,
    sell: u32,
}

impl OpinionCount {
    fn of(self, row: &str) -> u32 {
        match row {
            "buy" => self.buy,
            "hold" => self.hold,
            _ => self.sell,
        }
    }

    /// Counts a firm's opinion in its own words (KIS `invt_opnn`: BUY, 매수, Trading Buy,
    /// 비중확대, 중립, Hold, ...); an unrated one is not counted (false).
    fn add(&mut self, opinion: &str) -> bool {
        let o = opinion.trim().to_uppercase();
        let has = |words: &[&str]| words.iter().any(|w| o.contains(w));
        if o.is_empty() || has(&["NOT RATED", "N/R", "투자의견없음", "없음"]) || o == "NR" {
            return false;
        }
        if has(&[
            "UNDERPERFORM",
            "UNDERWEIGHT",
            "SELL",
            "REDUCE",
            "매도",
            "비중축소",
        ]) {
            self.sell += 1;
        } else if has(&[
            "BUY",
            "OUTPERFORM",
            "OVERWEIGHT",
            "ACCUMULATE",
            "매수",
            "비중확대",
        ]) {
            self.buy += 1;
        } else {
            self.hold += 1;
        }
        true
    }
}

enum Counts {
    /// The kept KR opinions on the columns' days ([`COLUMNS`]).
    Kept(Vec<KeptDay>),
    /// Newest month first: (period, counts — a count the source did not state stays unknown).
    Monthly(Vec<(String, MonthCount)>),
    /// The latest opinion of each firm.
    Latest(OpinionCount),
    /// Why none.
    None(Cause),
}

/// One month of the stored recommendation counts (`RecommendationTrend`): a bucket whose count —
/// or one of the two it sums — the source did not state is `None`, never 0 (G2-T4 LOW 10), with
/// the month's `blank_reason`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct MonthCount {
    buy: Option<u32>,
    hold: Option<u32>,
    sell: Option<u32>,
    why: Option<String>,
}

impl MonthCount {
    fn of(&self, row: &str) -> Option<u32> {
        match row {
            "buy" => self.buy,
            "hold" => self.hold,
            _ => self.sell,
        }
    }
}

fn opinion_counts(doc: &serde_json::Map<String, Value>) -> Counts {
    let monthly: Vec<(String, MonthCount)> = doc_array(doc, &["consensus", "recommendations"])
        .iter()
        .filter_map(|r| {
            let n = |k: &str| num_of(r, k).map(|v| v.max(0.0) as u32);
            let sum = |a: Option<u32>, b: Option<u32>| a.zip(b).map(|(a, b)| a + b);
            let period = str_of(r, "period");
            let why = str_of(r, "blank_reason");
            (!period.is_empty()).then(|| {
                (
                    period.to_owned(),
                    MonthCount {
                        buy: sum(n("strong_buy"), n("buy")),
                        hold: n("hold"),
                        sell: sum(n("sell"), n("strong_sell")),
                        why: (!why.is_empty()).then(|| why.to_owned()),
                    },
                )
            })
        })
        .collect();
    if !monthly.is_empty() {
        let mut monthly = monthly;
        monthly.sort_by(|a, b| b.0.cmp(&a.0));
        return Counts::Monthly(monthly);
    }
    let mut latest: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
    for o in doc_array(doc, &["consensus", "opinions"]) {
        let (firm, date, opinion) = (str_of(o, "firm"), str_of(o, "date"), str_of(o, "opinion"));
        if firm.is_empty() || opinion.is_empty() {
            continue;
        }
        if latest.get(firm).is_none_or(|(held, _)| date > *held) {
            latest.insert(firm, (date, opinion));
        }
    }
    if latest.is_empty() {
        return Counts::None(cause("CONSENSUS_MISSING", "저장 분석에 증권사 의견이 없음"));
    }
    let mut c = OpinionCount::default();
    for (_, opinion) in latest.values() {
        c.add(opinion);
    }
    Counts::Latest(c)
}

#[cfg(test)]
mod tests {
    use stock_analysis::consensus::{ConsensusRow, Kind};

    use super::{Counts, KeptDay, OpinionCount, Targets, kept_on, opinion_counts};

    fn d(text: &str) -> i32 {
        stock_analysis::time::parse_date(text).expect("a date")
    }

    fn opinion(day: &str, firm: &str, target: Option<f64>, text: &str, seen: i64) -> ConsensusRow {
        ConsensusRow {
            instrument_id: "005930".into(),
            market: "KR".into(),
            kind: Kind::Target,
            period_kind: None,
            period_end: None,
            metric: "target_price".into(),
            stat: "VALUE".into(),
            firm: Some(firm.into()),
            value: target,
            text: Some(text.into()),
            observed_on: d(day),
            available_at_ns: seen,
            source_id: "kis_invest_opinion".into(),
            source_revision: "opinions_005930".into(),
            currency: target.map(|_| "KRW".into()),
            rule_version: "t".into(),
            computed_at_ns: 0,
        }
    }

    /// Each firm's latest opinion of the 180 days up to the day (the first day included): a
    /// firm's newer opinion replaces its older one, one without a target leaves the firm out of
    /// the targets, an unrated one out of the counts; an older day reads the opinions as they
    /// stood then.
    #[test]
    fn the_kept_opinions_read_each_firms_latest_of_the_window() {
        let rows = [
            opinion("2026-09-01", "A증권", Some(90_000.0), "매수", 20),
            opinion("2026-10-10", "A증권", Some(100_000.0), "BUY", 50),
            opinion("2026-08-01", "B증권", Some(80_000.0), "중립", 15),
            opinion("2026-10-01", "B증권", None, "Not Rated", 40),
            opinion("2026-04-17", "C증권", Some(70_000.0), "매도", 10),
            opinion("2026-04-16", "D증권", Some(60_000.0), "Trading Buy", 5),
            opinion("2026-10-15", "E증권", Some(1.0), "매수", 60),
        ];
        let kept: Vec<&ConsensusRow> = rows.iter().collect();
        assert_eq!(
            kept_on(&kept, d("2026-10-14")),
            KeptDay {
                targets: Some(Targets {
                    avg: 85_000.0,
                    high: 100_000.0,
                    low: 70_000.0,
                    firms: 2
                }),
                opinions: Some(OpinionCount {
                    buy: 1,
                    hold: 0,
                    sell: 1
                }),
                available_ns: 50,
            }
        );
        assert_eq!(
            kept_on(&kept, d("2026-09-14")),
            KeptDay {
                targets: Some(Targets {
                    avg: 75_000.0,
                    high: 90_000.0,
                    low: 60_000.0,
                    firms: 4
                }),
                opinions: Some(OpinionCount {
                    buy: 2,
                    hold: 1,
                    sell: 1
                }),
                available_ns: 20,
            }
        );
        assert_eq!(kept_on(&kept, d("2025-01-01")), KeptDay::default());
    }

    /// A month whose source left a count out is no count of 0: the bucket summing it is unknown
    /// with the month's reason; the full months read as before (G2-T4 LOW 10).
    #[test]
    fn a_month_without_a_count_is_not_zero() {
        let doc = serde_json::json!({"consensus": {"recommendations": [
            {"period": "2026-10-01", "strong_buy": 3, "buy": 4, "hold": 5, "sell": null,
             "strong_sell": 0, "blank_reason": "Finnhub recommendation 원문에 sell 카운트가 없음"},
            {"period": "2026-09-01", "strong_buy": 1, "buy": 2, "hold": 3, "sell": 1,
             "strong_sell": 1, "blank_reason": null},
        ]}});
        let Counts::Monthly(months) = opinion_counts(doc.as_object().expect("doc")) else {
            panic!("monthly counts");
        };
        let (period, newest) = &months[0];
        assert_eq!(period, "2026-10-01");
        assert_eq!(
            (newest.of("buy"), newest.of("hold"), newest.of("sell")),
            (Some(7), Some(5), None)
        );
        assert_eq!(
            newest.why.as_deref(),
            Some("Finnhub recommendation 원문에 sell 카운트가 없음")
        );
        assert_eq!(months[1].1.of("sell"), Some(2));
        assert_eq!(months[1].1.why, None);
    }
}
