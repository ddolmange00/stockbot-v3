//! The bundle's evidence and tables per report section (`plan/impl/COMPANY-REPORT.md` §1, §2),
//! computed from [`Sources`] — every number by code, every gap with its cause.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use serde_json::{Map, Value};
use stock_analysis::daily_view::ViewSeries;
use stock_analysis::report::contract::{Cause, Grade, Row, Unit};
use stock_analysis::staging::PeriodRow;
use stock_analysis::valuation::{
    CapitalInputs, DcfInputs, MethodRange, beta, cost_of_equity, dcf, gap_pct, percentile_rank,
    quantile, s_rim, scenario_range, wacc,
};
use stock_domain::market::MarketId;

use super::sources::{Sources, day_after_ns, filed_instant_ns};
use super::{Builder, Num, cause, row, table};
use crate::report::config::ReportConfig;

const A: Grade = Grade::A;

fn currency(market: MarketId) -> Unit {
    match market {
        MarketId::Kr => Unit::Krw,
        MarketId::Us => Unit::Usd,
    }
}

/// A period's availability: the UTC midnight after its filing date, else its ingestion.
fn period_available_ns(p: &PeriodRow) -> i64 {
    p.available_date.map_or(p.ingested_at_ns, day_after_ns)
}

fn period_label(p: &PeriodRow) -> String {
    match (p.period_type.as_str(), p.fiscal_quarter) {
        ("ANNUAL", _) => format!("{}A", p.fiscal_year),
        (_, Some(q)) => format!("{}Q{q}", p.fiscal_year),
        _ => p.period.clone(),
    }
}

fn amount(p: &PeriodRow, field: &str) -> Option<f64> {
    p.number(field).map(|v| v * p.unit as f64)
}

fn ratio(field: &str) -> bool {
    field.ends_with("_pct") || field == "interest_coverage" || field == "eps"
}

/// The value of `field` of `p` in base units (amounts × unit; ratios and EPS as stated).
fn value(p: &PeriodRow, field: &str) -> Option<f64> {
    if ratio(field) {
        p.number(field)
    } else {
        amount(p, field)
    }
}

fn doc_path<'a>(doc: &'a Map<String, Value>, path: &[&str]) -> Option<&'a Value> {
    let mut at = doc.get(path[0])?;
    for key in &path[1..] {
        at = at.get(*key)?;
    }
    Some(at)
}

fn doc_number(doc: &Map<String, Value>, path: &[&str]) -> Option<f64> {
    doc_path(doc, path)?.as_f64().filter(|v| v.is_finite())
}

fn doc_array<'a>(doc: &'a Map<String, Value>, path: &[&str]) -> Vec<&'a Value> {
    doc_path(doc, path)
        .and_then(Value::as_array)
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Fills every section of `b` from `s`.
pub fn fill(b: &mut Builder, s: &Sources, root: &Path) {
    let config = ReportConfig::load(root).ok();
    if let Ok(doc) = &s.doc
        && let Some(name) = doc_path(doc, &["identity", "name"]).and_then(Value::as_str)
    {
        b.set_name(name);
    }
    let quote = quote(b, s);
    let periods = pit_periods(s);
    earnings(b, s, &periods);
    statements(b, s, &periods);
    business(b, s);
    let valuation = valuation(b, s, &periods, quote.as_ref(), config.as_ref());
    cover(b, s, quote.as_ref(), valuation);
    shareholder(b, s, &periods, quote.as_ref());
    dilution(b, s);
    market(b, s, quote.as_ref());
    chart(b, s);
    calendar(b, s);
    risks(b, s);
}

/// The last close and the 52-week figures.
struct Quote {
    price: f64,
    price_id: String,
    shares: Option<f64>,
}

fn last_bars(series: &ViewSeries, n: usize) -> &[f64] {
    let from = series.close.len().saturating_sub(n);
    &series.close[from..]
}

fn quote(b: &mut Builder, s: &Sources) -> Option<Quote> {
    let unit = currency(s.market);
    let at = b.as_of_ns();
    let series = match &s.series {
        Ok(series) => series,
        Err(c) => {
            b.missing("quote", &c.code, c.detail.clone());
            return None;
        }
    };
    let Some(own) = series.get(&s.symbol).filter(|v| !v.close.is_empty()) else {
        b.missing("quote", "BARS_MISSING", "이 종목의 일봉이 없음");
        return None;
    };
    let last = *own.close.last()?;
    let day = own.days.last().map(ToString::to_string).unwrap_or_default();
    let price_id = b.number(Num {
        id: "Q-CLOSE".into(),
        input: "quote",
        label: format!("종가 ({day})"),
        value: last,
        unit,
        decimals: 0,
        grade: A,
        source: "lake D1 (수정주가 보기)".into(),
        available_ns: at,
    })?;
    let year = last_bars(own, 252);
    let (high, low) = year
        .iter()
        .fold((f64::MIN, f64::MAX), |(h, l), v| (h.max(*v), l.min(*v)));
    for (id, label, v, u, d) in [
        ("Q-52W-HIGH", "52주 최고 종가", high, unit, 0),
        ("Q-52W-LOW", "52주 최저 종가", low, unit, 0),
        (
            "Q-52W-POS",
            "52주 범위 안 위치",
            if high > low {
                (last - low) / (high - low) * 100.0
            } else {
                f64::NAN
            },
            Unit::Pct,
            1,
        ),
        (
            "Q-FROM-HIGH",
            "52주 최고 대비",
            (last / high - 1.0) * 100.0,
            Unit::Pct,
            1,
        ),
    ] {
        b.number(Num {
            id: id.into(),
            input: "quote",
            label: label.into(),
            value: v,
            unit: u,
            decimals: d,
            grade: A,
            source: "lake D1 252거래일 (코드 계산)".into(),
            available_ns: at,
        });
    }
    b.ok("quote");
    let shares = s.doc.as_ref().ok().and_then(|doc| {
        doc_number(doc, &["valuation", "shares_outstanding"])
            .or_else(|| doc_number(doc, &["market_snapshot", "listed_shares"]))
    });
    if let Some(shares) = shares {
        b.number(Num {
            id: "Q-SHARES".into(),
            input: "quote",
            label: "발행주식수".into(),
            value: shares,
            unit: Unit::Shares,
            decimals: 0,
            grade: A,
            source: "1단 분석 valuation.shares_outstanding".into(),
            available_ns: s.doc_cutoff_ns.unwrap_or(at).min(at),
        });
        b.number(Num {
            id: "Q-MCAP".into(),
            input: "quote",
            label: "시가총액 (종가 × 발행주식수)".into(),
            value: last * shares,
            unit,
            decimals: 0,
            grade: A,
            source: "코드 계산".into(),
            available_ns: at,
        });
    }
    Some(Quote {
        price: last,
        price_id,
        shares,
    })
}

/// The filed periods known at the instant, the latest revision of each.
fn pit_periods(s: &Sources) -> Vec<PeriodRow> {
    let mut by_key: BTreeMap<(String, i32, Option<i32>), PeriodRow> = BTreeMap::new();
    for p in &s.periods {
        if period_available_ns(p) > s.as_of_ns {
            continue;
        }
        let key = (p.period_type.clone(), p.fiscal_year, p.fiscal_quarter);
        if by_key
            .get(&key)
            .is_none_or(|held| p.revision > held.revision)
        {
            by_key.insert(key, p.clone());
        }
    }
    by_key.into_values().collect()
}

fn annual(periods: &[PeriodRow], n: usize) -> Vec<&PeriodRow> {
    let mut out: Vec<&PeriodRow> = periods
        .iter()
        .filter(|p| p.period_type == "ANNUAL")
        .collect();
    out.sort_by_key(|p| p.fiscal_year);
    let from = out.len().saturating_sub(n);
    out[from..].to_vec()
}

fn quarters(periods: &[PeriodRow], n: usize) -> Vec<&PeriodRow> {
    let mut out: Vec<&PeriodRow> = periods
        .iter()
        .filter(|p| p.period_type == "QUARTERLY")
        .collect();
    out.sort_by_key(|p| (p.fiscal_year, p.fiscal_quarter));
    let from = out.len().saturating_sub(n);
    out[from..].to_vec()
}

fn is_3m(p: &PeriodRow) -> bool {
    p.income_basis.as_deref() == Some("QUARTER_3M")
}

/// One period field as evidence: its id, or why it is blank.
fn period_cell(
    b: &mut Builder,
    p: &PeriodRow,
    input: &str,
    field: &str,
    label: &str,
    unit: Unit,
    decimals: u32,
) -> Result<String, Cause> {
    if input == "financials_quarterly" && !ratio(field) && !is_3m(p) && field != "total_assets" {
        return Err(cause(
            "PERIOD_BASIS_NOT_3M",
            format!(
                "{} 손익 기간이 3개월이 아님({})",
                period_label(p),
                p.income_basis.as_deref().unwrap_or("미표기")
            ),
        ));
    }
    let Some(v) = value(p, field) else {
        return Err(cause(
            "FIELD_NOT_FILED",
            format!("{} {label} 없음", period_label(p)),
        ));
    };
    b.number(Num {
        id: format!("FIN-{}-{}", period_label(p), field.to_ascii_uppercase()),
        input,
        label: format!("{} {label}", period_label(p)),
        value: v,
        unit,
        decimals,
        grade: A,
        source: format!("{} {}", p.source_id, p.source_revision),
        available_ns: period_available_ns(p),
    })
    .ok_or_else(|| {
        cause(
            "FIELD_NOT_FILED",
            format!("{} {label} 없음", period_label(p)),
        )
    })
}

/// A computed ratio cell (`num / den × 100`).
#[allow(clippy::too_many_arguments)]
fn computed_cell(
    b: &mut Builder,
    p: &PeriodRow,
    input: &str,
    id: &str,
    label: &str,
    num: Option<f64>,
    den: Option<f64>,
    unit: Unit,
) -> Result<String, Cause> {
    let (Some(n), Some(d)) = (num, den) else {
        return Err(cause(
            "FIELD_NOT_FILED",
            format!("{} {label}: 입력 없음", period_label(p)),
        ));
    };
    if d == 0.0 {
        return Err(cause(
            "DENOMINATOR_ZERO",
            format!("{} {label}: 분모 0", period_label(p)),
        ));
    }
    let v = if unit == Unit::Pct {
        n / d * 100.0
    } else {
        n / d
    };
    b.number(Num {
        id: format!("FIN-{}-{id}", period_label(p)),
        input,
        label: format!("{} {label}", period_label(p)),
        value: v,
        unit,
        decimals: if unit == Unit::Pct { 1 } else { 2 },
        grade: A,
        source: "공시 재무에서 코드 계산".into(),
        available_ns: period_available_ns(p),
    })
    .ok_or_else(|| cause("NOT_COMPUTABLE", format!("{} {label}", period_label(p))))
}

fn earnings(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
    let unit = currency(s.market);
    for (input, list, title, id) in [
        (
            "financials_annual",
            annual(periods, 5),
            "연간 손익 (최근 5년)",
            "earnings_annual",
        ),
        (
            "financials_quarterly",
            quarters(periods, 8),
            "분기 손익 (최근 8분기)",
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
        for (rid, label, numf) in [
            ("OPM", "영업이익률", "operating_profit"),
            ("NPM", "순이익률", "net_income"),
        ] {
            let cells = list
                .iter()
                .map(|p| {
                    if input == "financials_quarterly" && !is_3m(p) {
                        return Err(cause("PERIOD_BASIS_NOT_3M", "3개월 손익이 아님"));
                    }
                    computed_cell(
                        b,
                        p,
                        input,
                        rid,
                        label,
                        amount(p, numf),
                        amount(p, "revenue"),
                        Unit::Pct,
                    )
                })
                .collect();
            rows.push(row(rid, label, cells));
        }
        let yoy = list
            .iter()
            .map(|p| {
                p.number("revenue_yoy_pct")
                    .ok_or_else(|| cause("FIELD_NOT_FILED", "매출 YoY 없음"))
                    .and_then(|_| {
                        period_cell(b, p, input, "revenue_yoy_pct", "매출 YoY", Unit::Pct, 1)
                    })
            })
            .collect();
        rows.push(row("revenue_yoy", "매출 YoY", yoy));
        b.table(table(
            id,
            "earnings",
            title,
            &[input],
            columns,
            rows,
            Some("공시 재무(연결 우선), 금액은 원 단위 환산, 비율은 코드 계산".into()),
        ));
    }
    consensus(b, s);
}

fn consensus(b: &mut Builder, s: &Sources) {
    let unit = currency(s.market);
    let Ok(doc) = &s.doc else {
        b.missing("consensus", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    let at = s.doc_cutoff_ns.unwrap_or(s.as_of_ns).min(s.as_of_ns);
    let mut rows = Vec::new();
    for (key, label) in [
        ("target_price_avg", "목표가 평균"),
        ("target_price_median", "목표가 중앙값"),
        ("target_price_high", "목표가 최고"),
        ("target_price_low", "목표가 최저"),
    ] {
        let cell = doc_number(doc, &["consensus", key])
            .and_then(|v| {
                b.number(Num {
                    id: format!("CON-{}", key.to_ascii_uppercase()),
                    input: "consensus",
                    label: label.into(),
                    value: v,
                    unit,
                    decimals: 0,
                    grade: Grade::B,
                    source: "증권사 컨센서스 (저장 분석)".into(),
                    available_ns: at,
                })
            })
            .ok_or_else(|| cause("CONSENSUS_MISSING", format!("{label} 없음")));
        rows.push(row(key, label, vec![cell]));
    }
    let firms = doc_number(doc, &["consensus", "target_firm_count"])
        .or_else(|| doc_number(doc, &["consensus", "firm_count"]))
        .and_then(|v| {
            b.number(Num {
                id: "CON-FIRMS".into(),
                input: "consensus",
                label: "목표가 제시 증권사 수".into(),
                value: v,
                unit: Unit::Count,
                decimals: 0,
                grade: Grade::B,
                source: "증권사 컨센서스 (저장 분석)".into(),
                available_ns: at,
            })
        })
        .ok_or_else(|| cause("CONSENSUS_MISSING", "증권사 수 없음"));
    rows.push(row("firms", "증권사 수", vec![firms]));
    if rows.iter().all(|r| {
        matches!(
            r.cells[0],
            stock_analysis::report::contract::Cell::Blank { .. }
        )
    }) {
        b.missing(
            "consensus",
            "CONSENSUS_MISSING",
            "저장 분석에 컨센서스가 없음",
        );
    } else {
        b.ok("consensus");
    }
    rows.push(row(
        "revisions",
        "전망치 수정 추이",
        vec![Err(cause(
            "CONSENSUS_HISTORY_NOT_PRODUCED",
            "전망치 as-of 이력(consensus.v1, N3)이 아직 없음",
        ))],
    ));
    rows.push(row(
        "surprise",
        "서프라이즈 이력",
        vec![Err(cause(
            "SURPRISE_NOT_PRODUCED",
            "발표 직전 컨센서스 대비 실적(consensus.v1, N3)이 아직 없음",
        ))],
    ));
    b.table(table(
        "consensus",
        "earnings",
        "컨센서스",
        &["consensus"],
        vec![("value".into(), "값".into())],
        rows,
        None,
    ));
}

fn statements(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
    let unit = currency(s.market);
    let list = annual(periods, 3);
    if list.is_empty() {
        b.missing("statements", "PERIODS_MISSING", "공시 재무 기간이 없음");
        return;
    }
    b.ok("statements");
    let input = "statements";
    let columns: Vec<(String, String)> = list
        .iter()
        .map(|p| (period_label(p), period_label(p)))
        .collect();
    let mut rows = Vec::new();
    for (field, label) in [
        ("total_assets", "자산총계"),
        ("total_liabilities", "부채총계"),
        ("total_equity", "자본총계"),
        ("cash_and_equivalents", "현금성자산"),
        ("operating_cash_flow", "영업현금흐름"),
        ("free_cash_flow", "잉여현금흐름(FCF)"),
        ("net_debt", "순차입금"),
    ] {
        let cells = list
            .iter()
            .map(|p| period_cell(b, p, input, field, label, unit, 0))
            .collect();
        rows.push(row(field, label, cells));
    }
    let capex = list
        .iter()
        .map(|p| {
            match (
                amount(p, "operating_cash_flow"),
                amount(p, "free_cash_flow"),
            ) {
                (Some(ocf), Some(fcf)) => b
                    .number(Num {
                        id: format!("FIN-{}-CAPEX", period_label(p)),
                        input,
                        label: format!("{} 설비투자 (영업현금흐름 − FCF)", period_label(p)),
                        value: ocf - fcf,
                        unit,
                        decimals: 0,
                        grade: A,
                        source: "공시 재무에서 코드 계산".into(),
                        available_ns: period_available_ns(p),
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", "설비투자")),
                _ => Err(cause("FIELD_NOT_FILED", "영업현금흐름 또는 FCF 없음")),
            }
        })
        .collect();
    rows.push(row("capex", "설비투자", capex));
    let borrowings: Vec<Result<String, Cause>> = list
        .iter()
        .map(|p| {
            let parts = [
                "short_term_borrowings",
                "bonds_payable",
                "long_term_borrowings",
            ];
            let filed: Vec<f64> = parts.iter().filter_map(|f| amount(p, f)).collect();
            if filed.is_empty() {
                return Err(cause("FIELD_NOT_FILED", "차입금 계정 없음"));
            }
            b.number(Num {
                id: format!("FIN-{}-DEBT", period_label(p)),
                input,
                label: format!(
                    "{} 이자부 차입금 (단기차입금+사채+장기차입금)",
                    period_label(p)
                ),
                value: filed.iter().sum(),
                unit,
                decimals: 0,
                grade: A,
                source: "공시 재무에서 코드 계산".into(),
                available_ns: period_available_ns(p),
            })
            .ok_or_else(|| cause("NOT_COMPUTABLE", "차입금"))
        })
        .collect();
    rows.push(row("debt", "이자부 차입금", borrowings));
    let quality: Vec<Result<String, Cause>> = list
        .iter()
        .map(|p| {
            computed_cell(
                b,
                p,
                input,
                "OCF-NI",
                "영업현금흐름 / 순이익",
                amount(p, "operating_cash_flow"),
                amount(p, "net_income"),
                Unit::Multiple,
            )
        })
        .collect();
    rows.push(row("ocf_to_ni", "이익의 질 (OCF/NI)", quality));
    let accruals: Vec<Result<String, Cause>> = list
        .iter()
        .map(|p| {
            let num = match (amount(p, "net_income"), amount(p, "operating_cash_flow")) {
                (Some(ni), Some(ocf)) => Some(ni - ocf),
                _ => None,
            };
            computed_cell(
                b,
                p,
                input,
                "ACCRUAL",
                "발생액 비율 ((순이익−OCF)/자산)",
                num,
                amount(p, "total_assets"),
                Unit::Pct,
            )
        })
        .collect();
    rows.push(row("accruals", "발생액 비율", accruals));
    for (field, label, u, d) in [
        ("debt_ratio_pct", "부채비율", Unit::Pct, 1),
        ("current_ratio_pct", "유동비율", Unit::Pct, 1),
        ("interest_coverage", "이자보상배율", Unit::Multiple, 1),
    ] {
        let cells = list
            .iter()
            .map(|p| period_cell(b, p, input, field, label, u, d))
            .collect();
        rows.push(row(field, label, cells));
    }
    for (rid, label) in [
        ("receivables", "매출채권"),
        ("inventory", "재고자산"),
        ("payables", "매입채무"),
        ("depreciation", "감가상각비"),
        ("working_capital_days", "운전자본 회전일수"),
    ] {
        rows.push(row(
            rid,
            label,
            list.iter()
                .map(|_| {
                    Err(cause(
                        "STATEMENT_LINE_NOT_PRODUCED",
                        format!("{label} 계정은 재무 전 라인 정규화(statements.v1, N1) 뒤"),
                    ))
                })
                .collect(),
        ));
    }
    b.table(table(
        "statements_summary",
        "statements",
        "재무제표 요약 (연간)",
        &["statements"],
        columns,
        rows,
        Some(
            "발생액 비율 = (순이익 − 영업현금흐름) / 자산총계. 설비투자 = 영업현금흐름 − FCF"
                .into(),
        ),
    ));
}

fn business(b: &mut Builder, s: &Sources) {
    let at = s.doc_cutoff_ns.unwrap_or(s.as_of_ns).min(s.as_of_ns);
    match &s.doc {
        Ok(doc) => {
            let mut rows = Vec::new();
            for (key, label) in [("sector", "업종"), ("industry", "산업")] {
                let cell = doc_path(doc, &["identity", key])
                    .and_then(Value::as_str)
                    .and_then(|t| {
                        b.text(
                            format!("PROF-{}", key.to_ascii_uppercase()),
                            "profile",
                            label.into(),
                            t,
                            Unit::Text,
                            A,
                            "기준 정보 (저장 분석 identity)".into(),
                            None,
                            at,
                        )
                    })
                    .ok_or_else(|| cause("PROFILE_FIELD_MISSING", format!("{label} 없음")));
                rows.push(row(key, label, vec![cell]));
            }
            for (i, fact) in doc_array(doc, &["business_facts"])
                .iter()
                .take(6)
                .enumerate()
            {
                let text = fact
                    .get("text")
                    .and_then(Value::as_str)
                    .or_else(|| fact.as_str())
                    .unwrap_or("");
                let cell = b
                    .text(
                        format!("PROF-FACT-{i}"),
                        "profile",
                        "사업 내용(공시 발췌)".into(),
                        text,
                        Unit::Text,
                        A,
                        format!("사업보고서 {}", str_of(fact, "receipt_no")),
                        fact.get("source_url")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        at,
                    )
                    .ok_or_else(|| cause("PROFILE_FIELD_MISSING", "사업 내용 없음"));
                rows.push(row(&format!("fact{i}"), "사업 내용", vec![cell]));
            }
            b.ok("profile");
            b.table(table(
                "profile",
                "business",
                "기업 개요",
                &["profile"],
                vec![("value".into(), "내용".into())],
                rows,
                None,
            ));
        }
        Err(c) => b.missing("profile", &c.code, c.detail.clone()),
    }
    b.missing(
        "segments",
        "SEGMENTS_NOT_PRODUCED",
        "부문별 매출·이익(segments.v1, N8)이 아직 생산되지 않음",
    );
    b.missing(
        "relations",
        "RELATIONS_NOT_PRODUCED",
        "공급망 관계(relations.v1 KR, N8)가 아직 생산되지 않음",
    );
    match &s.peers {
        Ok(peers) => {
            let unit = currency(s.market);
            if let Some(date) = &s.peers_as_of {
                b.text(
                    "PEER-ASOF".into(),
                    "peers",
                    "피어 배수 기준일 (1단 분석 스냅샷, 현재값)".into(),
                    date,
                    Unit::Date,
                    A,
                    "1단 분석 스냅샷".into(),
                    None,
                    s.as_of_ns,
                );
            }
            let mut rows = Vec::new();
            for peer in peers {
                let mut cells = Vec::new();
                for (key, v, u, d) in [
                    ("PER", peer.per, Unit::Multiple, 1),
                    ("PBR", peer.pbr, Unit::Multiple, 2),
                    ("MCAP", peer.market_cap, unit, 0),
                ] {
                    cells.push(
                        v.and_then(|v| {
                            b.number(Num {
                                id: format!("PEER-{}-{key}", peer.symbol),
                                input: "peers",
                                label: format!("{} {key}", peer.name),
                                value: v,
                                unit: u,
                                decimals: d,
                                grade: A,
                                source: "1단 분석 (같은 업종)".into(),
                                available_ns: s.as_of_ns,
                            })
                        })
                        .ok_or_else(|| {
                            cause("PEER_FIELD_MISSING", format!("{} {key} 없음", peer.name))
                        }),
                    );
                }
                rows.push(row(&peer.symbol, &peer.name, cells));
            }
            b.ok("peers");
            b.table(table(
                "peers",
                "valuation",
                "같은 업종 피어 비교",
                &["peers"],
                vec![
                    ("per".into(), "PER".into()),
                    ("pbr".into(), "PBR".into()),
                    ("mcap".into(), "시가총액".into()),
                ],
                rows,
                Some(format!(
                    "업종 키 {} 의 1단 분석 종목 중 시가총액이 가까운 순 {}개 · 1단 스냅샷 {} 의 현재 배수 — 피어 밴드가 아니라 현재값 비교",
                    s.sector_key.as_deref().unwrap_or("-"),
                    super::sources::PEERS_MAX,
                    s.peers_as_of
                        .as_deref()
                        .unwrap_or("(스냅샷이 날짜 필드를 싣지 않음)")
                )),
            ));
        }
        Err(c) => b.missing("peers", &c.code, c.detail.clone()),
    }
}

/// The weekly closes of `series` (each ISO week's last session), aligned by week key.
fn weekly(series: &ViewSeries) -> BTreeMap<(i32, u32), f64> {
    let mut out = BTreeMap::new();
    for (day, close) in series.days.iter().zip(&series.close) {
        let week = day.iso_week();
        out.insert((week.year(), week.week()), *close);
    }
    out
}

fn weekly_returns(own: &ViewSeries, index: &ViewSeries, weeks: usize) -> (Vec<f64>, Vec<f64>) {
    let (a, m) = (weekly(own), weekly(index));
    let keys: Vec<&(i32, u32)> = a.keys().filter(|k| m.contains_key(*k)).collect();
    let from = keys.len().saturating_sub(weeks + 1);
    let keys = &keys[from..];
    let mut ra = Vec::new();
    let mut rm = Vec::new();
    for pair in keys.windows(2) {
        let (p, q) = (pair[0], pair[1]);
        ra.push(a[q] / a[p] - 1.0);
        rm.push(m[q] / m[p] - 1.0);
    }
    (ra, rm)
}

/// The fair-value range per scenario, for the cover.
struct Range {
    bear: String,
    base: String,
    bull: String,
    gaps: [Option<String>; 3],
}

#[allow(clippy::too_many_lines)]
fn valuation(
    b: &mut Builder,
    s: &Sources,
    periods: &[PeriodRow],
    quote: Option<&Quote>,
    config: Option<&ReportConfig>,
) -> Option<Range> {
    let unit = currency(s.market);
    let at = s.as_of_ns;
    let Some(quote) = quote else {
        b.missing(
            "valuation",
            "QUOTE_MISSING",
            "종가가 없어 밸류에이션을 계산하지 않음",
        );
        return None;
    };
    let Some(config) = config else {
        b.missing(
            "valuation",
            "VALUATION_CONFIG_UNREADABLE",
            "config/company_report.v1.json 을 읽지 못함",
        );
        return None;
    };
    let assumptions = &config.valuation;
    let mcode = s.market.code();
    let years = annual(periods, 5);
    let latest = years.last().copied();
    let shares = quote.shares;
    let calc = |b: &mut Builder, id: &str, label: &str, v: f64, u: Unit, d: u32| {
        b.number(Num {
            id: id.into(),
            input: "valuation",
            label: label.into(),
            value: v,
            unit: u,
            decimals: d,
            grade: A,
            source: "코드 계산".into(),
            available_ns: at,
        })
    };
    let assume =
        |b: &mut Builder, id: &str, label: &str, v: f64, u: Unit, d: u32, source: String| {
            b.number(Num {
                id: id.into(),
                input: "valuation",
                label: label.into(),
                value: v,
                unit: u,
                decimals: d,
                grade: Grade::D,
                source,
                available_ns: at,
            })
        };
    // Current multiples.
    let eps = latest.and_then(|p| p.number("eps"));
    let equity = latest.and_then(|p| amount(p, "total_equity"));
    let revenue = latest.and_then(|p| amount(p, "revenue"));
    let net_income = latest.and_then(|p| amount(p, "net_income"));
    let mut mult_rows = Vec::new();
    let per = eps.filter(|e| *e > 0.0).map(|e| quote.price / e);
    let bps = match (equity, shares) {
        (Some(e), Some(sh)) if sh > 0.0 => Some(e / sh),
        _ => None,
    };
    let pbr = bps.filter(|v| *v > 0.0).map(|v| quote.price / v);
    let psr = match (revenue, shares) {
        (Some(r), Some(sh)) if r > 0.0 => Some(quote.price * sh / r),
        _ => None,
    };
    for (id, label, v, why) in [
        (
            "VAL-PER",
            "PER (종가 / 최근 연간 EPS)",
            per,
            "EPS 없음 또는 0 이하",
        ),
        (
            "VAL-PBR",
            "PBR (종가 / 최근 연간 BPS)",
            pbr,
            "자본 또는 주식수 없음",
        ),
        (
            "VAL-PSR",
            "PSR (시가총액 / 최근 연간 매출)",
            psr,
            "매출 또는 주식수 없음",
        ),
    ] {
        let cell = v
            .and_then(|v| calc(b, id, label, v, Unit::Multiple, 2))
            .ok_or_else(|| cause("MULTIPLE_NOT_COMPUTABLE", why));
        mult_rows.push(row(id, label, vec![cell]));
    }
    mult_rows.push(row(
        "VAL-EVEBITDA",
        "EV/EBITDA",
        vec![Err(cause(
            "EBITDA_NOT_PRODUCED",
            "감가상각비 계정이 재무 전 라인 정규화(statements.v1, N1) 뒤에 생김",
        ))],
    ));
    // The bands (lead 6e 2026-10-14: computed per request, point in time): each session of the
    // window, its raw close (as traded — the view series is split-adjusted) over the annual figure
    // filed by that day; PBR and PSR with that day's listed shares (`instrument_reference`).
    let filed = |field: &str, per_share: bool| -> Vec<(NaiveDate, f64)> {
        let mut out: Vec<(NaiveDate, f64)> = annual(periods, 10)
            .iter()
            .filter_map(|p| {
                let value = if per_share {
                    p.number(field)
                } else {
                    amount(p, field)
                }?;
                let day =
                    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(period_available_ns(p))
                        .date_naive();
                Some((day, value))
            })
            .collect();
        out.sort_by_key(|(day, _)| *day);
        out
    };
    let known_by = |list: &[(NaiveDate, f64)], day: NaiveDate| {
        list.iter()
            .rev()
            .find(|(known, _)| *known <= day)
            .map(|(_, value)| *value)
    };
    let (eps_filed, equity_filed, revenue_filed) = (
        filed("eps", true),
        filed("total_equity", false),
        filed("revenue", false),
    );
    let shares_by_day: &[(NaiveDate, f64)] = s.shares.as_deref().unwrap_or(&[]);
    let window_start = s
        .raw_close
        .keys()
        .next_back()
        .map(|last| *last - chrono::Duration::days(i64::from(assumptions.band_years) * 365));
    let window: Vec<(NaiveDate, f64)> = s
        .raw_close
        .iter()
        .filter(|(day, _)| window_start.is_some_and(|start| **day >= start))
        .map(|(day, close)| (*day, *close))
        .collect();
    let band_per: Vec<f64> = window
        .iter()
        .filter_map(|(day, close)| {
            let eps = known_by(&eps_filed, *day).filter(|e| *e > 0.0)?;
            Some(close / eps)
        })
        .collect();
    let per_shares_of = |filed: &[(NaiveDate, f64)]| -> Vec<f64> {
        window
            .iter()
            .filter_map(|(day, close)| {
                let shares = known_by(shares_by_day, *day)?;
                let figure = known_by(filed, *day).filter(|v| *v > 0.0)?;
                Some(close * shares / figure)
            })
            .collect()
    };
    let (band_pbr, band_psr) = (per_shares_of(&equity_filed), per_shares_of(&revenue_filed));
    let q = &assumptions.band_quantiles;
    let band_years = assumptions.band_years;
    let band_row = |b: &mut Builder,
                    name: &str,
                    series: &[f64],
                    current: Option<f64>,
                    short: &str|
     -> (stock_analysis::report::contract::Row, [Option<f64>; 3]) {
        let band = [q.bear, q.base, q.bull].map(|p| quantile(series, p));
        let mut cells = Vec::new();
        for ((scenario, quant), suffix) in ["bear", "base", "bull"]
            .iter()
            .zip(band)
            .zip(["P25", "P50", "P75"])
        {
            cells.push(
                quant
                    .and_then(|v| {
                        calc(
                            b,
                            &format!("VAL-{name}-BAND-{suffix}"),
                            &format!("{name} {band_years}년 밴드 {scenario} 분위"),
                            v,
                            Unit::Multiple,
                            1,
                        )
                    })
                    .ok_or_else(|| cause("BAND_SHORT_HISTORY", short)),
            );
        }
        cells.push(
            current
                .and_then(|c| percentile_rank(series, c))
                .and_then(|v| {
                    calc(
                        b,
                        &format!("VAL-{name}-PCTILE"),
                        &format!("현재 {name} 의 {band_years}년 분위"),
                        v,
                        Unit::Pct,
                        0,
                    )
                })
                .ok_or_else(|| {
                    cause(
                        "BAND_SHORT_HISTORY",
                        format!("현재 {name} 분위를 계산할 수 없음"),
                    )
                }),
        );
        (
            row(
                &format!("VAL-{name}-BAND"),
                &format!("{name} {band_years}년 밴드 (하·중·상 분위, 현재 분위)"),
                cells,
            ),
            band,
        )
    };
    let (per_row, band) = band_row(
        b,
        "PER",
        &band_per,
        per,
        "PER 밴드를 만들 일봉·EPS 가 모자람",
    );
    mult_rows.push(per_row);
    match &s.shares {
        Ok(_) => {
            for (name, series, current) in [("PBR", &band_pbr, pbr), ("PSR", &band_psr, psr)] {
                let (band_cells, _) = band_row(
                    b,
                    name,
                    series,
                    current,
                    "밴드를 만들 일봉·연간 재무·그날의 상장주식수가 모자람",
                );
                mult_rows.push(band_cells);
            }
        }
        Err(c) => {
            for (id, label) in [("VAL-PBR-BAND", "PBR 밴드"), ("VAL-PSR-BAND", "PSR 밴드")] {
                mult_rows.push(row(id, label, vec![Err(c.clone())]));
            }
        }
    }
    let shares_span = match shares_by_day {
        [first, .., last] => format!(" · 상장주식수 이력 {} ~ {}", first.0, last.0),
        [only] => format!(" · 상장주식수 이력 {} 하루", only.0),
        [] => String::new(),
    };
    b.table(table(
        "multiples",
        "valuation",
        "배수 — 현재와 5년 밴드",
        &["valuation"],
        vec![("value".into(), "값".into())],
        mult_rows,
        Some(format!(
            "밴드 = 최근 {band_years}년 매 거래일의 원주가(그날 체결 가격, 수정주가 아님) ÷ 그날까지 공시된 연간 EPS · \
             BPS(자본 ÷ 그날 상장주식수) · SPS(매출 ÷ 그날 상장주식수) 의 분위(하 {} · 중 {} · 상 {}){shares_span}",
            q.bear, q.base, q.bull
        )),
    ));
    // The assumption table.
    let mut assumption_rows = Vec::new();
    let rf = s.risk_free.as_ref().map(|(v, _, _)| *v);
    let rf_cell = match &s.risk_free {
        Ok((v, _, avail)) => b
            .number(Num {
                id: "ASM-RF".into(),
                input: "valuation",
                label: "무위험금리 (10년 국채)".into(),
                value: *v,
                unit: Unit::Pct,
                decimals: 2,
                grade: A,
                source: assumptions
                    .risk_free
                    .get(mcode)
                    .map(|r| r.source.clone())
                    .unwrap_or_default(),
                available_ns: *avail,
            })
            .ok_or_else(|| cause("RISK_FREE_MISSING", "무위험금리")),
        Err(c) => Err(c.clone()),
    };
    assumption_rows.push(row("rf", "무위험금리", vec![rf_cell]));
    let erp = assumptions.equity_premium.pct.get(mcode).copied();
    let erp_source = format!(
        "{} (읽은 날 {})",
        assumptions.equity_premium.source.as_str().unwrap_or(""),
        assumptions.equity_premium.read_at.as_deref().unwrap_or("-")
    );
    assumption_rows.push(row(
        "erp",
        "주식 위험 프리미엄 (ERP)",
        vec![
            erp.and_then(|v| {
                assume(
                    b,
                    "ASM-ERP",
                    "주식 위험 프리미엄",
                    v,
                    Unit::Pct,
                    2,
                    erp_source.clone(),
                )
            })
            .ok_or_else(|| cause("ASSUMPTION_MISSING", "ERP")),
        ],
    ));
    let beta_value = match &s.series {
        Ok(series) => match (series.get(&s.symbol), series.get(&s.market_index)) {
            (Some(own), Some(index)) => {
                let (ra, rm) = weekly_returns(own, index, assumptions.beta_weeks);
                beta(&ra, &rm, assumptions.beta_min_weeks).map_err(|g| cause(g.code, g.detail))
            }
            _ => Err(cause(
                "BETA_INDEX_MISSING",
                format!("{} 일봉 없음", s.market_index),
            )),
        },
        Err(c) => Err(c.clone()),
    };
    assumption_rows.push(row(
        "beta",
        "베타",
        vec![beta_value.clone().and_then(|v| {
            calc(
                b,
                "ASM-BETA",
                &format!(
                    "베타 (주간 수익률, {} 대비 최근 {}주)",
                    s.market_index, assumptions.beta_weeks
                ),
                v,
                Unit::Multiple,
                2,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "베타"))
        })],
    ));
    let ke = match (rf, erp, beta_value.as_ref()) {
        (Ok(rf), Some(erp), Ok(beta)) => Some(cost_of_equity(rf / 100.0, *beta, erp / 100.0)),
        _ => None,
    };
    assumption_rows.push(row(
        "ke",
        "자기자본비용 (CAPM)",
        vec![
            ke.and_then(|v| {
                calc(
                    b,
                    "ASM-KE",
                    "자기자본비용 = 무위험금리 + 베타 × ERP",
                    v * 100.0,
                    Unit::Pct,
                    2,
                )
            })
            .ok_or_else(|| cause("COST_OF_EQUITY_MISSING", "무위험금리·ERP·베타 중 없음")),
        ],
    ));
    let tax = assumptions.tax_rate.pct.get(mcode).copied();
    let tax_source = assumptions
        .tax_rate
        .source
        .get(mcode)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    assumption_rows.push(row(
        "tax",
        "법정 세율 (지방세 포함)",
        vec![
            tax.and_then(|v| {
                assume(
                    b,
                    "ASM-TAX",
                    "법정 최고 세율",
                    v,
                    Unit::Pct,
                    2,
                    tax_source.clone(),
                )
            })
            .ok_or_else(|| cause("ASSUMPTION_MISSING", "세율")),
        ],
    ));
    let debt = latest.map(|p| {
        [
            "short_term_borrowings",
            "bonds_payable",
            "long_term_borrowings",
        ]
        .iter()
        .filter_map(|f| amount(p, f))
        .sum::<f64>()
    });
    let interest = latest.and_then(|p| amount(p, "interest_paid"));
    let kd = match (interest, debt, rf) {
        (Some(i), Some(d), _) if d > 0.0 && i > 0.0 => {
            Some((i / d, "이자지급 / 이자부 차입금 (공시 재무)".to_owned(), A))
        }
        (_, _, Ok(rf)) => Some((
            (rf + assumptions.debt_spread_pct) / 100.0,
            format!("무위험금리 + 가산 {}%p [U]", assumptions.debt_spread_pct),
            Grade::D,
        )),
        _ => None,
    };
    assumption_rows.push(row(
        "kd",
        "세전 타인자본비용",
        vec![
            kd.as_ref()
                .and_then(|(v, source, grade)| {
                    b.number(Num {
                        id: "ASM-KD".into(),
                        input: "valuation",
                        label: "세전 타인자본비용".into(),
                        value: v * 100.0,
                        unit: Unit::Pct,
                        decimals: 2,
                        grade: *grade,
                        source: source.clone(),
                        available_ns: at,
                    })
                })
                .ok_or_else(|| cause("COST_OF_DEBT_MISSING", "차입금·이자 또는 무위험금리 없음")),
        ],
    ));
    let market_cap = shares.map(|sh| sh * quote.price);
    let w = match (ke, kd.as_ref(), tax, market_cap) {
        (Some(ke), Some((kd, _, _)), Some(tax), Some(cap)) => wacc(&CapitalInputs {
            cost_of_equity: ke,
            cost_of_debt: *kd,
            tax_rate: tax / 100.0,
            equity_value: cap,
            debt: debt.unwrap_or(0.0),
        })
        .ok(),
        _ => None,
    };
    assumption_rows.push(row(
        "wacc",
        "가중평균자본비용 (WACC)",
        vec![
            w.and_then(|v| calc(b, "ASM-WACC", "WACC (시가 가중)", v * 100.0, Unit::Pct, 2))
                .ok_or_else(|| {
                    cause(
                        "WACC_MISSING",
                        "자기자본비용·타인자본비용·세율·시가총액 중 없음",
                    )
                }),
        ],
    ));
    let g_cfg = assumptions.terminal_growth.pct.get(mcode).copied();
    let g = match (g_cfg, rf) {
        (Some(g), Ok(rf)) => Some(g.min(rf)),
        (Some(g), Err(_)) => Some(g),
        _ => None,
    };
    let g_source = format!(
        "{} — {}",
        assumptions
            .terminal_growth
            .source
            .get(mcode)
            .and_then(Value::as_str)
            .unwrap_or(""),
        assumptions.terminal_growth.rule.as_deref().unwrap_or("")
    );
    assumption_rows.push(row(
        "g",
        "영구성장률",
        vec![
            g.and_then(|v| assume(b, "ASM-G", "영구성장률", v, Unit::Pct, 2, g_source.clone()))
                .ok_or_else(|| cause("ASSUMPTION_MISSING", "영구성장률")),
        ],
    ));
    let revenues: Vec<f64> = years.iter().filter_map(|p| amount(p, "revenue")).collect();
    let growth = if revenues.len() >= 4 {
        let (first, last) = (revenues[revenues.len() - 4], revenues[revenues.len() - 1]);
        (first > 0.0 && last > 0.0).then(|| ((last / first).powf(1.0 / 3.0) - 1.0) * 100.0)
    } else {
        None
    }
    .map(|v| {
        v.clamp(
            assumptions.dcf_growth_floor_pct,
            assumptions.dcf_growth_cap_pct,
        )
    });
    assumption_rows.push(row(
        "growth",
        "명시 기간 성장률",
        vec![
            growth
                .and_then(|v| {
                    b.number(Num {
                        id: "ASM-GROWTH".into(),
                        input: "valuation",
                        label: format!(
                            "명시 기간 성장률 = 최근 3년 매출 CAGR, {}~{}% 로 자름 [U 범위]",
                            assumptions.dcf_growth_floor_pct, assumptions.dcf_growth_cap_pct
                        ),
                        value: v,
                        unit: Unit::Pct,
                        decimals: 1,
                        grade: Grade::D,
                        source: "공시 재무에서 코드 계산 + 범위 가정".into(),
                        available_ns: at,
                    })
                })
                .ok_or_else(|| cause("GROWTH_SHORT_HISTORY", "연간 매출 4개년이 없음")),
        ],
    ));
    b.table(table(
        "valuation_assumptions",
        "cover",
        "가정 표 (값·출처·시점)",
        &["valuation"],
        vec![("value".into(), "값".into())],
        assumption_rows,
        Some(format!(
            "가정 판본 {}. [U] = 데이터로 정하지 못한 값: 타인자본 가산 {}%p, 성장률 범위 {}~{}%, 시나리오 이동(성장 ±{}%p, WACC ∓{}%p), RIM 지속계수 {}/{}/{}, 밴드 분위 {}/{}/{}",
            assumptions.revision,
            assumptions.debt_spread_pct,
            assumptions.dcf_growth_floor_pct,
            assumptions.dcf_growth_cap_pct,
            assumptions.dcf_scenarios.bull.growth_shift_pct,
            assumptions.dcf_scenarios.bear.wacc_shift_pct,
            assumptions.rim_persistence.bear,
            assumptions.rim_persistence.base,
            assumptions.rim_persistence.bull,
            q.bear,
            q.base,
            q.bull
        )),
    ));
    // Methods.
    let mut methods: Vec<MethodRange> = Vec::new();
    let mut method_rows = Vec::new();
    let mut put = |b: &mut Builder, method: &str, label: &str, values: [Result<f64, Cause>; 3]| {
        let ids: Vec<Result<String, Cause>> = values
            .iter()
            .zip(["BEAR", "BASE", "BULL"])
            .map(|(v, scen)| match v {
                Ok(v) => b
                    .number(Num {
                        id: format!("VAL-{method}-{scen}"),
                        input: "valuation",
                        label: format!("{label} {scen} 주당가치"),
                        value: *v,
                        unit,
                        decimals: 0,
                        grade: Grade::D,
                        source: "코드 계산 (가정 표의 값)".into(),
                        available_ns: at,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned())),
                Err(c) => Err(c.clone()),
            })
            .collect();
        if let [Ok(bear), Ok(base), Ok(bull)] = &values {
            methods.push(MethodRange {
                method: method.to_owned(),
                bear: *bear,
                base: *base,
                bull: *bull,
            });
        }
        method_rows.push(row(method, label, ids));
    };
    // DCF.
    let fcf = latest.and_then(|p| amount(p, "free_cash_flow"));
    let net_debt = latest.and_then(|p| {
        amount(p, "net_debt").or_else(|| {
            let cash = amount(p, "cash_and_equivalents").unwrap_or(0.0)
                + amount(p, "short_term_financial_assets").unwrap_or(0.0);
            debt.map(|d| d - cash)
        })
    });
    let dcf_values = ["bear", "base", "bull"].map(|scen| {
        let shift = match scen {
            "bear" => assumptions.dcf_scenarios.bear,
            "base" => assumptions.dcf_scenarios.base,
            _ => assumptions.dcf_scenarios.bull,
        };
        match (fcf, growth, w, g, shares, net_debt) {
            (Some(fcf), Some(growth), Some(w), Some(g), Some(shares), Some(net_debt)) => {
                dcf(&DcfInputs {
                    fcff: fcf,
                    growth: (growth + shift.growth_shift_pct) / 100.0,
                    years: assumptions.dcf_years,
                    terminal_growth: g / 100.0,
                    wacc: w + shift.wacc_shift_pct / 100.0,
                    net_debt,
                    shares,
                })
                .map_err(|gap| cause(gap.code, gap.detail))
            }
            (_, _, None, ..) if rf.is_err() => Err(cause(
                "RISK_FREE_MISSING",
                "무위험금리가 없어 WACC 를 계산하지 않음",
            )),
            _ => Err(cause(
                "DCF_INPUT_MISSING",
                "FCF·성장률·WACC·영구성장률·주식수·순차입금 중 없음",
            )),
        }
    });
    put(b, "DCF", "DCF (FCF 2단계)", dcf_values);
    // S-RIM.
    let roe = match (net_income, equity) {
        (Some(ni), Some(eq)) if eq > 0.0 => Some(ni / eq),
        _ => None,
    };
    let p = &assumptions.rim_persistence;
    let rim_values = [p.bear, p.base, p.bull].map(|omega| match (equity, roe, ke, shares) {
        (Some(eq), Some(roe), Some(ke), Some(sh)) => {
            s_rim(eq, roe, ke, omega, sh).map_err(|gap| cause(gap.code, gap.detail))
        }
        (_, _, None, _) if rf.is_err() => Err(cause(
            "RISK_FREE_MISSING",
            "무위험금리가 없어 자기자본비용을 계산하지 않음",
        )),
        _ => Err(cause(
            "RIM_INPUT_MISSING",
            "자본·ROE·자기자본비용·주식수 중 없음",
        )),
    });
    put(b, "SRIM", "S-RIM (잔여이익)", rim_values);
    // The PER band applied to the current EPS.
    let band_values = band.map(|q| match (q, eps) {
        (Some(q), Some(e)) if e > 0.0 => Ok(q * e),
        _ => Err(cause(
            "BAND_SHORT_HISTORY",
            "PER 밴드 또는 양(+)의 EPS 없음",
        )),
    });
    put(b, "PERBAND", "PER 밴드 × 현재 EPS", band_values);
    let range = scenario_range(&methods).ok();
    let mut range_ids = None;
    if let Some(range) = &range {
        let mut ids = Vec::new();
        let mut gaps = [None, None, None];
        for (i, (scen, v)) in [
            ("BEAR", range.bear),
            ("BASE", range.base),
            ("BULL", range.bull),
        ]
        .iter()
        .enumerate()
        {
            let id = calc(
                b,
                &format!("VAL-FAIR-{scen}"),
                &format!("적정가 {scen} (방법 {}개 중앙값)", range.methods),
                *v,
                unit,
                0,
            );
            gaps[i] = gap_pct(*v, quote.price).and_then(|gp| {
                calc(
                    b,
                    &format!("VAL-GAP-{scen}"),
                    &format!("현재가 대비 {scen} 적정가 괴리"),
                    gp,
                    Unit::Pct,
                    1,
                )
            });
            ids.push(id);
        }
        if let [Some(bear), Some(base), Some(bull)] =
            [ids[0].clone(), ids[1].clone(), ids[2].clone()]
        {
            range_ids = Some(Range {
                bear,
                base,
                bull,
                gaps,
            });
        }
    }
    b.table(table(
        "valuation_methods",
        "valuation",
        "내재가치 — 방법별 bear / base / bull 주당가치",
        &["valuation"],
        vec![
            ("bear".into(), "bear".into()),
            ("base".into(), "base".into()),
            ("bull".into(), "bull".into()),
        ],
        method_rows,
        Some("DCF: FCF = 영업현금흐름 − 설비투자(이자 가산 없음), 시나리오마다 성장률·WACC 이동. S-RIM: 지속계수 bear/base/bull. 적정가 = 값을 낸 방법들의 시나리오별 중앙값".into()),
    ));
    b.ok("valuation");
    range_ids
}

fn cover(b: &mut Builder, _s: &Sources, quote: Option<&Quote>, range: Option<Range>) {
    let Some(quote) = quote else {
        return;
    };
    let mut rows = vec![row("price", "현재가", vec![Ok(quote.price_id.clone())])];
    match range {
        Some(range) => {
            rows.push(row(
                "fair",
                "적정가 (bear · base · bull)",
                vec![Ok(range.bear), Ok(range.base), Ok(range.bull)],
            ));
            rows.push(row(
                "gap",
                "현재가 대비 괴리",
                range
                    .gaps
                    .into_iter()
                    .map(|g| g.ok_or_else(|| cause("NOT_COMPUTABLE", "괴리")))
                    .collect(),
            ));
        }
        None => rows.push(row(
            "fair",
            "적정가",
            vec![Err(cause(
                "VALUATION_NO_METHOD",
                "값을 낸 평가 방법이 없음 — 밸류에이션 표의 원인 참조",
            ))],
        )),
    }
    b.table(table(
        "cover_fair_value",
        "cover",
        "시나리오별 적정가",
        &["quote", "valuation"],
        vec![
            ("bear".into(), "bear".into()),
            ("base".into(), "base".into()),
            ("bull".into(), "bull".into()),
        ],
        rows,
        None,
    ));
}

fn shareholder(b: &mut Builder, s: &Sources, periods: &[PeriodRow], quote: Option<&Quote>) {
    let unit = currency(s.market);
    match &s.dividends {
        Ok(dividends) if !dividends.events.is_empty() => {
            let mut per_year: BTreeMap<i32, f64> = BTreeMap::new();
            for event in &dividends.events {
                *per_year.entry(event.date.year()).or_default() += event.cash;
            }
            let years: Vec<i32> = per_year.keys().rev().take(5).rev().copied().collect();
            let mut dps = Vec::new();
            let mut payout = Vec::new();
            for year in &years {
                let v = per_year[year];
                dps.push(
                    b.number(Num {
                        id: format!("DIV-{year}-DPS"),
                        input: "dividends",
                        label: format!(
                            "{year} 주당 현금배당 ({} 연도 합)",
                            dividends.basis.label()
                        ),
                        value: v,
                        unit,
                        decimals: if s.market == MarketId::Us { 2 } else { 0 },
                        grade: A,
                        source: "corporate_actions DIVIDEND".into(),
                        available_ns: s.as_of_ns,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", "배당")),
                );
                let ni = periods
                    .iter()
                    .find(|p| p.period_type == "ANNUAL" && p.fiscal_year == *year)
                    .and_then(|p| amount(p, "net_income"));
                payout.push(match (ni, quote.and_then(|q| q.shares)) {
                    (Some(ni), Some(sh)) if ni > 0.0 => b
                        .number(Num {
                            id: format!("DIV-{year}-PAYOUT"),
                            input: "dividends",
                            label: format!("{year} 배당성향 (DPS × 현재 주식수 / 순이익)"),
                            value: v * sh / ni * 100.0,
                            unit: Unit::Pct,
                            decimals: 1,
                            grade: A,
                            source: "코드 계산 (현재 주식수 기준 근사)".into(),
                            available_ns: s.as_of_ns,
                        })
                        .ok_or_else(|| cause("NOT_COMPUTABLE", "배당성향")),
                    _ => Err(cause(
                        "PAYOUT_NOT_COMPUTABLE",
                        "그해 순이익(양수) 또는 주식수 없음",
                    )),
                });
            }
            b.ok("dividends");
            b.table(table(
                "dividends",
                "shareholder",
                "배당 이력",
                &["dividends"],
                years
                    .iter()
                    .map(|y| (y.to_string(), y.to_string()))
                    .collect(),
                vec![
                    row("dps", "주당 배당", dps),
                    row("payout", "배당성향", payout),
                ],
                Some(match dividends.left_out_text() {
                    Some(left_out) => format!(
                        "배당성향은 현재 발행주식수로 근사 — 과거 주식수 이력은 N5 뒤 · 합에서 빠진 배당: {left_out}"
                    ),
                    None => "배당성향은 현재 발행주식수로 근사 — 과거 주식수 이력은 N5 뒤".into(),
                }),
            ));
        }
        Ok(dividends) => match dividends.left_out_text() {
            Some(left_out) => b.missing(
                "dividends",
                "DIVIDEND_ROWS_NOT_USABLE",
                format!("현금배당 기록은 있으나 쓸 수 있는 것이 없음 — {left_out}"),
            ),
            None => b.missing(
                "dividends",
                "NO_DIVIDEND_RECORDED",
                "기업행동 원장에 현금배당 기록이 없음",
            ),
        },
        Err(c) => b.missing("dividends", &c.code, c.detail.clone()),
    }
    let Ok(doc) = &s.doc else {
        b.missing("ownership", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    let at = s.doc_cutoff_ns.unwrap_or(s.as_of_ns).min(s.as_of_ns);
    let mut rows = Vec::new();
    for (key, label) in [
        ("major_holders", "대량보유·최대주주 변동"),
        ("insider_trades", "임원·내부자 거래"),
        ("treasury_events", "자기주식"),
    ] {
        let items = doc_array(doc, &["governance", key]);
        if items.is_empty() {
            rows.push(row(
                key,
                label,
                vec![Err(cause("GOVERNANCE_EMPTY", format!("{label} 기록 없음")))],
            ));
            continue;
        }
        for (i, item) in items.iter().take(5).enumerate() {
            let text = summary_line(item);
            let when = ["date", "filed_at", "rcept_dt", "transaction_date"]
                .iter()
                .find_map(|k| item.get(*k).and_then(Value::as_str))
                .and_then(filed_instant_ns)
                .unwrap_or(at)
                .min(at);
            let cell = b
                .text(
                    format!("GOV-{}-{i}", key.to_ascii_uppercase()),
                    "ownership",
                    label.into(),
                    &text,
                    Unit::Text,
                    A,
                    "DART/SEC 공시 (저장 분석 governance)".into(),
                    None,
                    when,
                )
                .ok_or_else(|| cause("GOVERNANCE_EMPTY", label.to_owned()));
            rows.push(row(&format!("{key}{i}"), label, vec![cell]));
        }
    }
    b.ok("ownership");
    rows.push(row(
        "largest_holder",
        "최대주주·특수관계인 지분",
        vec![Err(cause(
            "OWNERSHIP_LEDGER_NOT_PRODUCED",
            "최대주주·특수관계인 지분 이력(ownership.v1, N5)이 아직 없음",
        ))],
    ));
    b.table(table(
        "governance",
        "shareholder",
        "지배구조·주주 변동",
        &["ownership"],
        vec![("value".into(), "내용".into())],
        rows,
        None,
    ));
}

/// A governance or dilution item in one line: its non-empty scalar fields.
fn summary_line(item: &Value) -> String {
    match item {
        Value::Object(map) => map
            .iter()
            .filter(|(k, _)| !k.ends_with("revision") && !k.ends_with("_url") && *k != "receipt_no")
            .filter_map(|(k, v)| match v {
                Value::String(t) if !t.is_empty() => Some(format!("{k}: {t}")),
                Value::Number(n) => Some(format!("{k}: {n}")),
                _ => None,
            })
            .take(6)
            .collect::<Vec<_>>()
            .join(" · "),
        Value::String(t) => t.clone(),
        other => other.to_string(),
    }
}

fn dilution(b: &mut Builder, s: &Sources) {
    let Ok(doc) = &s.doc else {
        b.missing("dilution", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    let at = s.doc_cutoff_ns.unwrap_or(s.as_of_ns).min(s.as_of_ns);
    let mut rows = Vec::new();
    for (key, label) in [
        ("dilution_events", "희석 공시 (CB·BW·EB·유상증자)"),
        ("dilution_proxies", "희석 가능 물량 표지"),
    ] {
        for (i, item) in doc_array(doc, &["governance", key])
            .iter()
            .take(6)
            .enumerate()
        {
            let when = ["date", "filed_at", "rcept_dt"]
                .iter()
                .find_map(|k| item.get(*k).and_then(Value::as_str))
                .and_then(filed_instant_ns)
                .unwrap_or(at)
                .min(at);
            let cell = b
                .text(
                    format!("DIL-{}-{i}", key.to_ascii_uppercase()),
                    "dilution",
                    label.into(),
                    &summary_line(item),
                    Unit::Text,
                    A,
                    "DART 주요사항보고서 (저장 분석 governance)".into(),
                    None,
                    when,
                )
                .ok_or_else(|| cause("DILUTION_EMPTY", label.to_owned()));
            rows.push(row(&format!("{key}{i}"), label, vec![cell]));
        }
    }
    for (rid, label, code, detail) in [
        (
            "unconverted",
            "미전환 잔액·현 전환가·리픽싱 하한",
            "DILUTION_LEDGER_NOT_PRODUCED",
            "발행 결정 + 전환가액 조정 + 전환청구 추적(dilution.v1, N4) 뒤",
        ),
        (
            "lockup",
            "보호예수 해제 일정",
            "LOCKUP_NOT_PRODUCED",
            "KSD 의무예치 해석(dilution.v1, N4) 뒤",
        ),
    ] {
        rows.push(row(rid, label, vec![Err(cause(code, detail))]));
    }
    b.ok("dilution");
    b.table(table(
        "dilution",
        "dilution",
        "희석·오버행",
        &["dilution"],
        vec![("value".into(), "내용".into())],
        rows,
        None,
    ));
}

fn market(b: &mut Builder, s: &Sources, quote: Option<&Quote>) {
    let unit = currency(s.market);
    let at = s.doc_cutoff_ns.unwrap_or(s.as_of_ns).min(s.as_of_ns);
    let mut rows = Vec::new();
    match &s.doc {
        Ok(doc) => {
            let flow_rows = doc_array(doc, &["investor_flow", "rows"]);
            if flow_rows.is_empty() {
                b.missing("flows", "FLOWS_EMPTY", "저장 분석에 투자자별 매매가 없음");
            } else {
                for (group, label) in [("foreign", "외국인"), ("institution", "기관")] {
                    let mut cells = Vec::new();
                    for n in [20usize, 60] {
                        let take: Vec<f64> = flow_rows
                            .iter()
                            .rev()
                            .take(n)
                            .filter_map(|r| {
                                r.get(format!("{group}_net_value")).and_then(Value::as_f64)
                            })
                            .collect();
                        cells.push(if take.len() < n.min(flow_rows.len()) || take.is_empty() {
                            Err(cause(
                                "FLOWS_SHORT",
                                format!("{n}일 순매수를 채울 행이 모자람"),
                            ))
                        } else {
                            b.number(Num {
                                id: format!("FLOW-{}-{n}D", group.to_ascii_uppercase()),
                                input: "flows",
                                label: format!("{label} 최근 {n}거래일 순매수 금액"),
                                value: take.iter().sum(),
                                unit,
                                decimals: 0,
                                grade: A,
                                source: "투자자별 매매 (저장 분석 investor_flow)".into(),
                                available_ns: at,
                            })
                            .ok_or_else(|| cause("NOT_COMPUTABLE", "순매수"))
                        });
                    }
                    rows.push(row(group, label, cells));
                }
                b.ok("flows");
            }
            let credit = doc_array(doc, &["credit_balance", "rows"]);
            let last_credit = credit
                .last()
                .and_then(|r| r.get("loan_balance_ratio_pct"))
                .and_then(Value::as_f64);
            rows.push(row(
                "credit",
                "신용잔고율",
                vec![
                    last_credit
                        .and_then(|v| {
                            b.number(Num {
                                id: "MKT-CREDIT-RATIO".into(),
                                input: "shorting",
                                label: "신용잔고율 (최근)".into(),
                                value: v,
                                unit: Unit::Pct,
                                decimals: 2,
                                grade: A,
                                source: "KIS 신용잔고 (저장 분석 credit_balance)".into(),
                                available_ns: at,
                            })
                        })
                        .ok_or_else(|| cause("CREDIT_MISSING", "신용잔고 없음")),
                ],
            ));
            b.ok("shorting");
        }
        Err(c) => {
            b.missing("flows", &c.code, c.detail.clone());
            b.missing("shorting", &c.code, c.detail.clone());
        }
    }
    rows.push(row(
        "foreign_limit",
        "외국인 한도 소진율",
        vec![Err(cause(
            "FOREIGN_LIMIT_NOT_PRODUCED",
            "KIS 현재가 응답 필드 확인(N7) 뒤",
        ))],
    ));
    if quote.is_some() {
        rows.push(row(
            "position",
            "52주 위치 · 최고 대비",
            vec![b_id(b, "Q-52W-POS"), b_id(b, "Q-FROM-HIGH")],
        ));
    }
    // Relative strength against the market and the sector index (three months, 63 sessions).
    let mut rs_cells = Vec::new();
    if let Ok(series) = &s.series {
        let ret = |id: &str| {
            series.get(id).and_then(|v| {
                let c = last_bars(v, 64);
                (c.len() == 64 && c[0] > 0.0).then(|| (c[63] / c[0] - 1.0) * 100.0)
            })
        };
        let own = ret(&s.symbol);
        let mk = ret(&s.market_index);
        let sector = s.sector_index.as_ref().ok().and_then(|id| ret(id));
        for (id, label, v) in [
            ("MKT-RET-3M", "3개월 수익률".to_owned(), own),
            (
                "MKT-RS-MARKET-3M",
                format!("3개월 {} 대비 초과수익", s.market_index),
                own.zip(mk).map(|(a, m)| a - m),
            ),
            (
                "MKT-RS-SECTOR-3M",
                format!(
                    "3개월 업종지수({}) 대비 초과수익",
                    s.sector_index.as_ref().map_or("-", |v| v.as_str())
                ),
                own.zip(sector).map(|(a, m)| a - m),
            ),
        ] {
            let unit = if id == "MKT-RET-3M" {
                Unit::Pct
            } else {
                Unit::Pp
            };
            rs_cells.push(
                v.and_then(|v| {
                    b.number(Num {
                        id: id.into(),
                        input: "sector",
                        label,
                        value: v,
                        unit,
                        decimals: 1,
                        grade: A,
                        source: "lake D1 63거래일 (코드 계산)".into(),
                        available_ns: s.as_of_ns,
                    })
                })
                .ok_or_else(|| match (&s.sector_index, id) {
                    (Err(c), "MKT-RS-SECTOR-3M") => c.clone(),
                    _ => cause("BARS_SHORT", "63거래일 일봉이 모자람"),
                }),
            );
        }
        b.ok("sector");
    } else if let Err(c) = &s.series {
        b.missing("sector", &c.code, c.detail.clone());
    }
    if !rs_cells.is_empty() {
        rows.push(row("rs", "3개월 수익률 · 시장 대비 · 업종 대비", rs_cells));
    }
    b.table(table(
        "market",
        "market",
        "수급·시장",
        &["flows", "shorting", "sector", "quote"],
        vec![
            ("c1".into(), "20거래일 / 값".into()),
            ("c2".into(), "60거래일 / 값".into()),
            ("c3".into(), "값".into()),
        ],
        rows,
        None,
    ));
}

/// An evidence id already in the bundle, or why not.
fn b_id(b: &Builder, id: &str) -> Result<String, Cause> {
    if b.ids.contains(id) {
        Ok(id.to_owned())
    } else {
        Err(cause("NOT_COMPUTABLE", id.to_owned()))
    }
}

/// Scenario rows the chart table holds at most.
const CHART_SCENARIOS_MAX: usize = 8;

/// A price the pattern block wrote: decimal text (the factory's grid) or a number.
fn pattern_price(value: &Value) -> Option<f64> {
    value
        .as_str()
        .and_then(|text| text.parse::<f64>().ok())
        .or_else(|| value.as_f64())
        .filter(|v| v.is_finite() && *v > 0.0)
}

/// The chart facts (decision a, `bundle::chart`): the desk's own pattern block on the last
/// completed D1 bar — the setups that stand and the scenario each active package's playbook draws
/// on them (entry, stop, structure floor, target: our playbook's rules, grade D, display only), or
/// the nearest setup that did not stand with its lines and its distance in ATR (grade A, computed
/// from the exchange bars), the count of setups whose structure did not form, and the runner's
/// CONFLUENCE band count (the bands stay the runner's).
fn chart(b: &mut Builder, s: &Sources) {
    match &s.pattern {
        Ok(pattern) => chart_facts(b, pattern, s.market, s.as_of_ns),
        Err(c) => b.missing("chart", &c.code, c.detail.clone()),
    }
}

/// [`chart`] of one pattern block (`bundle::chart::pattern_facts`) as of `at`.
fn chart_facts(b: &mut Builder, pattern: &Value, market: MarketId, at: i64) {
    let unit = currency(market);
    let decimals = if market == MarketId::Us { 2 } else { 0 };
    let rule = pattern["rule"]
        .as_str()
        .unwrap_or("DESK_PATTERN")
        .to_owned();
    let fact_source = format!("lake D1 완료 봉 · {rule}");
    let judged = pattern["as_of"].as_str().map(str::to_owned);
    if let Some(date) = &judged {
        b.text(
            "CHART-ASOF".into(),
            "chart",
            "판정 봉 날짜 (완료 D1)".into(),
            date,
            Unit::Date,
            A,
            fact_source.clone(),
            None,
            at,
        );
    }
    if let Some(price) = pattern_price(&pattern["last_price"]) {
        b.number(Num {
            id: "CHART-LAST".into(),
            input: "chart",
            label: "판정 가격 (판정 봉 종가)".into(),
            value: price,
            unit,
            decimals,
            grade: A,
            source: fact_source.clone(),
            available_ns: at,
        });
    }
    let mut rows = Vec::new();
    let lines = [
        ("entry", "ENTRY", "진입"),
        ("hard_stop", "STOP", "손절"),
        ("invalidation", "FLOOR", "구조 무효"),
        ("target", "TARGET", "목표"),
    ];
    let scenarios = pattern["scenarios"].as_array().cloned().unwrap_or_default();
    for (i, scenario) in scenarios.iter().take(CHART_SCENARIOS_MAX).enumerate() {
        let field = |key: &str| scenario.get(key).and_then(Value::as_str).unwrap_or("—");
        let mut name = format!(
            "{} · {} · {}",
            field("setup"),
            field("timing"),
            field("playbook")
        );
        if let Some(variant) = scenario.get("variant").and_then(Value::as_str) {
            name.push_str(&format!(" · {variant}"));
        }
        let mut cells = vec![
            b.text(
                format!("CHART-S{i}-SETUP"),
                "chart",
                "판정 봉에서 선 셋업 · 타이밍 · 플레이북".into(),
                &name,
                Unit::Text,
                A,
                fact_source.clone(),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "셋업")),
        ];
        let drawn = pattern_price(&scenario["entry"]).is_some();
        let why_none = || match scenario.get("cause") {
            Some(c) => cause(
                c["code"].as_str().unwrap_or("NO_SCENARIO"),
                c["text"].as_str().unwrap_or("시나리오를 그리지 않음"),
            ),
            None => cause("NO_SCENARIO", "시나리오를 그리지 않음"),
        };
        for (key, suffix, label) in lines {
            cells.push(match pattern_price(&scenario[key]) {
                Some(price) => b
                    .number(Num {
                        id: format!("CHART-S{i}-{suffix}"),
                        input: "chart",
                        label: format!("{name} 시나리오 {label} (플레이북 규칙)"),
                        value: price,
                        unit,
                        decimals,
                        grade: Grade::D,
                        source: format!(
                            "데스크 패턴 시나리오 · {rule} (표시 전용, 매매 입력 아님)"
                        ),
                        available_ns: at,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", label)),
                None if drawn => Err(cause("NOT_STATED", format!("시나리오에 {label} 없음"))),
                None => Err(why_none()),
            });
        }
        rows.push(row(&format!("s{i}"), &name, cells));
    }
    let mut notes = vec![format!(
        "판정 = 완료 D1 봉 {} · 시나리오 가격은 우리 플레이북 규칙(등급 D, 표시 전용 — 봇의 매매 입력 아님)",
        judged.as_deref().unwrap_or("—")
    )];
    if scenarios.len() > CHART_SCENARIOS_MAX {
        notes.push(format!(
            "셋업 {}개 중 앞 {CHART_SCENARIOS_MAX}개만 (커널 순서)",
            scenarios.len()
        ));
    }
    let near = &pattern["nearest_setup"];
    if near["code"] == "NEAREST_MISS" {
        let name = format!(
            "{} · {} — {}",
            near["setup"].as_str().unwrap_or("—"),
            near["timing"].as_str().unwrap_or("—"),
            near["text"].as_str().unwrap_or("판정 가드에 걸림")
        );
        let mut cells = vec![
            b.text(
                "CHART-NEAR-SETUP".into(),
                "chart",
                "가장 가까운 셋업 (서지 않음) · 걸린 조건".into(),
                &name,
                Unit::Text,
                A,
                fact_source.clone(),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "가장 가까운 셋업")),
        ];
        for (key, suffix, label) in &lines[..3] {
            cells.push(match pattern_price(&near[*key]) {
                Some(price) => b
                    .number(Num {
                        id: format!("CHART-NEAR-{suffix}"),
                        input: "chart",
                        label: format!("가장 가까운 셋업의 {label} 선"),
                        value: price,
                        unit,
                        decimals,
                        grade: A,
                        source: fact_source.clone(),
                        available_ns: at,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", *label)),
                None => Err(cause("NOT_STATED", format!("{label} 선 없음"))),
            });
        }
        cells.push(Err(cause(
            "NOT_STANDING",
            "셋업이 서지 않아 시나리오·목표 없음",
        )));
        rows.push(row("nearest", "가장 가까운 셋업 (서지 않음)", cells));
        if let Some(distance) = near["distance_atr"].as_f64() {
            b.number(Num {
                id: "CHART-NEAR-DIST".into(),
                input: "chart",
                label: "가장 가까운 셋업의 진입선까지 거리 (ATR14 배수, 음수 = 진입선 아래)".into(),
                value: distance,
                unit: Unit::Multiple,
                decimals: 2,
                grade: A,
                source: fact_source.clone(),
                available_ns: at,
            });
        }
    } else if let Some(text) = near["text"].as_str() {
        notes.push(format!(
            "{}: {text}",
            near["code"].as_str().unwrap_or("NEAREST")
        ));
    }
    if let Some(absent) = pattern["absent_setups"]
        .as_array()
        .filter(|a| !a.is_empty())
    {
        b.number(Num {
            id: "CHART-ABSENT".into(),
            input: "chart",
            label: "판정 봉까지 구조가 서지 않은 셋업 수".into(),
            value: absent.len() as f64,
            unit: Unit::Count,
            decimals: 0,
            grade: A,
            source: fact_source.clone(),
            available_ns: at,
        });
    }
    let levels = &pattern["levels"];
    let levels_absent = cause(
        levels["cause"]
            .as_str()
            .unwrap_or("LEVEL_FACT_NOT_PUBLISHED"),
        "러너 CONFLUENCE 띠 없음 (시나리오 띠 규칙은 셋업의 X 로 대체)",
    );
    match (levels["input"].as_str(), levels["bands"].as_f64()) {
        (Some("RUNNER_CONFLUENCE"), Some(bands)) => {
            b.number(Num {
                id: "CHART-BANDS".into(),
                input: "chart",
                label: "지지 CONFLUENCE 띠 수 (러너 구조 사실)".into(),
                value: bands,
                unit: Unit::Count,
                decimals: 0,
                grade: A,
                source: "러너 STRUCTURE.CONFLUENCE (HEALTHY)".into(),
                available_ns: at,
            });
            let nearest = &levels["nearest_support"];
            for (edge, suffix, label) in [("hi", "HI", "상단"), ("lo", "LO", "하단")] {
                if let Some(price) = pattern_price(&nearest[edge]) {
                    b.number(Num {
                        id: format!("CHART-SUPPORT-{suffix}"),
                        input: "chart",
                        label: format!("가까운 지지 띠 {label} (러너 구조 사실)"),
                        value: price,
                        unit,
                        decimals,
                        grade: A,
                        source: "러너 STRUCTURE.CONFLUENCE (HEALTHY)".into(),
                        available_ns: at,
                    });
                }
            }
        }
        _ => notes.push(format!(
            "CONFLUENCE 띠 없음 — {} (시나리오 띠 규칙은 셋업의 X 로 대체)",
            levels["cause"]
                .as_str()
                .unwrap_or("데스크 패턴 블록의 levels 에 input·cause 가 둘 다 없음")
        )),
    }
    for c in pattern["causes"].as_array().into_iter().flatten() {
        notes.push(format!(
            "{}: {}",
            c["code"].as_str().unwrap_or("CAUSE"),
            c["text"].as_str().unwrap_or("")
        ));
    }
    // No setup stood and none came near: the verdict itself is the row (an empty table is
    // dropped, and its note with it).
    if rows.is_empty() {
        let verdict: Vec<String> = pattern["causes"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(std::iter::once(near))
            .filter_map(|c| {
                let code = c["code"].as_str()?;
                Some(format!("{code} — {}", c["text"].as_str().unwrap_or("")))
            })
            .collect();
        let verdict = if verdict.is_empty() {
            "판정 결과 없음".to_owned()
        } else {
            verdict.join(" · ")
        };
        let mut cells = vec![
            b.text(
                "CHART-VERDICT".into(),
                "chart",
                "판정 봉의 셋업 판정".into(),
                &verdict,
                Unit::Text,
                A,
                fact_source.clone(),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "셋업 판정")),
        ];
        cells.extend((0..4).map(|_| Err(cause("NO_SETUP", "선 셋업이 없어 시나리오 없음"))));
        rows.push(row("verdict", "셋업 판정", cells));
    }
    b.ok("chart");
    b.table(table(
        "chart",
        "market",
        "차트 패턴 (데스크 DESK_PATTERN)",
        &["chart"],
        vec![
            ("setup".into(), "셋업 · 타이밍 · 플레이북".into()),
            ("entry".into(), "진입".into()),
            ("hard_stop".into(), "손절".into()),
            ("invalidation".into(), "구조 무효".into()),
            ("target".into(), "목표".into()),
        ],
        rows,
        Some(notes.join(" · ")),
    ));
    // The levels: the judged bar, its price, the runner's support bands, the nearest miss.
    let support_absent = if levels["input"] == "RUNNER_CONFLUENCE" {
        cause("NO_SUPPORT_BAND", "러너 CONFLUENCE 사실에 지지 띠가 없음")
    } else {
        levels_absent.clone()
    };
    let fact = |b: &Builder, id: &str, why: Cause| b_id(b, id).map_err(|_| why);
    let not_stated = |what: &str| cause("NOT_STATED", format!("데스크 패턴 블록에 {what} 없음"));
    let levels_rows = vec![
        row(
            "judged_on",
            "판정 봉",
            vec![fact(b, "CHART-ASOF", not_stated("판정 봉 날짜"))],
        ),
        row(
            "last_close",
            "판정 가격",
            vec![fact(b, "CHART-LAST", not_stated("판정 가격"))],
        ),
        row(
            "support_bands",
            "지지 띠 수 (러너 CONFLUENCE)",
            vec![fact(b, "CHART-BANDS", levels_absent)],
        ),
        row(
            "support_hi",
            "가까운 지지 띠 상단",
            vec![fact(b, "CHART-SUPPORT-HI", support_absent.clone())],
        ),
        row(
            "support_lo",
            "가까운 지지 띠 하단",
            vec![fact(b, "CHART-SUPPORT-LO", support_absent)],
        ),
        row(
            "nearest_distance",
            "가장 가까운 셋업 진입선까지 (ATR 배)",
            vec![fact(
                b,
                "CHART-NEAR-DIST",
                cause("NO_NEAREST_MISS", "서지 않은 가장 가까운 셋업이 없음"),
            )],
        ),
        row(
            "absent_setups",
            "구조가 서지 않은 셋업 수",
            vec![fact(
                b,
                "CHART-ABSENT",
                cause("NOT_APPLICABLE", "판정 봉에 선 셋업이 있어 목록 없음"),
            )],
        ),
    ];
    b.table(table(
        "chart_levels",
        "market",
        "차트 레벨",
        &["chart"],
        vec![("value".into(), "값".into())],
        levels_rows,
        None,
    ));
}

fn calendar(b: &mut Builder, s: &Sources) {
    let mut rows = Vec::new();
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(s.as_of_ns).date_naive();
    if let Ok(doc) = &s.doc
        && let Some(date) =
            doc_path(doc, &["upcoming_earnings", "event_date"]).and_then(Value::as_str)
    {
        let cell = b
            .text(
                "CAL-EARNINGS".into(),
                "calendar",
                "다음 실적 발표일".into(),
                date,
                Unit::Date,
                Grade::B,
                "실적 일정 (저장 분석 upcoming_earnings)".into(),
                None,
                s.doc_cutoff_ns.unwrap_or(s.as_of_ns).min(s.as_of_ns),
            )
            .ok_or_else(|| cause("EARNINGS_DATE_MISSING", "실적일"));
        rows.push(row("earnings", "실적 발표", vec![cell]));
    } else {
        rows.push(row(
            "earnings",
            "실적 발표",
            vec![Err(cause(
                "EARNINGS_DATE_MISSING",
                "저장 분석에 다음 실적일이 없음",
            ))],
        ));
    }
    if let Ok(dividends) = &s.dividends {
        let label = format!("배당 {}", dividends.basis.label());
        for (i, event) in dividends
            .events
            .iter()
            .filter(|event| event.date >= today)
            .take(2)
            .enumerate()
        {
            let cell = b
                .text(
                    format!("CAL-DIV-{i}"),
                    "calendar",
                    label.clone(),
                    &event.date.to_string(),
                    Unit::Date,
                    A,
                    "corporate_actions DIVIDEND".into(),
                    None,
                    s.as_of_ns,
                )
                .ok_or_else(|| cause("NOT_COMPUTABLE", label.clone()));
            rows.push(row(&format!("dividend{i}"), &label, vec![cell]));
        }
    }
    for (rid, label, code) in [
        ("agm", "주주총회", "KSD_EVENTS_NOT_READ"),
        ("lockup", "보호예수 해제", "LOCKUP_NOT_PRODUCED"),
        (
            "conversion",
            "전환 가능 시작일",
            "DILUTION_LEDGER_NOT_PRODUCED",
        ),
    ] {
        rows.push(row(
            rid,
            label,
            vec![Err(cause(
                code,
                format!("{label} 일정은 N4·KSD 이벤트 읽기 뒤"),
            ))],
        ));
    }
    b.ok("calendar");
    b.table(table(
        "calendar",
        "calendar",
        "이벤트 달력",
        &["calendar"],
        vec![("date".into(), "날짜".into())],
        rows,
        None,
    ));
}

fn risks(b: &mut Builder, s: &Sources) {
    let Ok(doc) = &s.doc else {
        b.missing("disclosures", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        b.missing("news", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    let mut rows = Vec::new();
    let disclosures = doc_array(doc, &["disclosures"]);
    for (i, d) in disclosures.iter().take(12).enumerate() {
        let filed = str_of(d, "filed_at");
        let Some(when) = filed_instant_ns(filed) else {
            continue;
        };
        let title = str_of(d, "title");
        let risk = str_of(d, "risk_level");
        let id = b.text(
            format!("DISC-{i}"),
            "disclosures",
            format!(
                "공시 ({filed}{})",
                if risk.is_empty() {
                    String::new()
                } else {
                    format!(", 위험 {risk}")
                }
            ),
            title,
            Unit::Text,
            A,
            format!("{} {}", str_of(d, "form_type"), str_of(d, "receipt_no")),
            d.get("source_url")
                .and_then(Value::as_str)
                .map(str::to_owned),
            when,
        );
        if let Some(id) = &id {
            for (k, f) in d
                .get("findings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(3)
                .enumerate()
            {
                b.text(
                    format!("{id}-F{k}"),
                    "disclosures",
                    format!("공시 사실 ({})", str_of(f, "category")),
                    str_of(f, "text"),
                    Unit::Text,
                    A,
                    format!(
                        "{} {}",
                        str_of(d, "receipt_no"),
                        str_of(f, "source_locator")
                    ),
                    None,
                    when,
                );
            }
            if let Some(digest) = d.get("llm_digest") {
                let text = digest
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                b.context(format!("CTX-{id}"), id.clone(), "DISCLOSURE_DIGEST", &text);
            }
            rows.push(row(&format!("disc{i}"), "공시", vec![Ok(id.clone())]));
        }
    }
    if disclosures.is_empty() {
        b.missing(
            "disclosures",
            "DISCLOSURES_EMPTY",
            "저장 분석에 공시가 없음",
        );
    } else {
        b.ok("disclosures");
    }
    let news = doc_array(doc, &["news"]);
    for (i, n) in news.iter().take(10).enumerate() {
        let published = str_of(n, "published_at");
        let Some(when) = filed_instant_ns(published) else {
            continue;
        };
        if let Some(id) = b.text(
            format!("NEWS-{i}"),
            "news",
            format!("뉴스 제목 ({}, {published})", str_of(n, "source")),
            str_of(n, "title"),
            Unit::Text,
            Grade::B,
            str_of(n, "source").to_owned(),
            n.get("url").and_then(Value::as_str).map(str::to_owned),
            when,
        ) {
            rows.push(row(&format!("news{i}"), "뉴스", vec![Ok(id)]));
        }
    }
    if news.is_empty() {
        b.missing("news", "NEWS_EMPTY", "저장 분석에 뉴스가 없음");
    } else {
        b.ok("news");
    }
    b.missing(
        "risk_factors",
        "RISK_FACTORS_NOT_PRODUCED",
        "사업보고서 위험 절·10-K Item 1A 원문(risk_factors.v1, N6)이 아직 없음",
    );
    b.table(table(
        "risk_disclosures",
        "risks",
        "공시·뉴스",
        &["disclosures", "news"],
        vec![("value".into(), "제목".into())],
        rows,
        Some(
            "공시 = A(1차), 뉴스 제목 = B(2차). 로컬 모델 요약은 맥락(L)으로만 — 인용 근거 아님"
                .into(),
        ),
    ));
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use stock_analysis::report::contract::{Cell, EvidenceValue};

    use super::*;

    fn blank_code(cell: &Cell) -> &str {
        match cell {
            Cell::Blank { blank } => &blank.code,
            Cell::Evidence { evidence_id } => panic!("an evidence cell {evidence_id}"),
        }
    }

    #[test]
    fn the_pattern_block_becomes_evidence_graded_by_what_it_is() {
        let at = 10_000_000_000;
        let mut b = Builder::new("KR", "005930", at);
        let pattern = json!({
            "rule": "desk-pattern.v1", "as_of": "2026-10-13", "last_price": "71300",
            "levels": {"input": "RUNNER_CONFLUENCE", "bands": 3},
            "causes": [],
            "scenarios": [
                {"setup": "A2", "timing": "T2", "playbook": "PB-BRK", "variant": "BREAKOUT",
                 "entry": "72400", "hard_stop": "69800", "invalidation": "70100", "target": null},
                {"setup": "C3", "timing": "T4", "playbook": "PB-PULL",
                 "cause": {"code": "NO_V2_PACKAGE_FOR_PAIR", "number": 1, "text": "없음"}}
            ]
        });
        chart_facts(&mut b, &pattern, MarketId::Kr, at);
        let bundle = b.finish().unwrap();
        let ev = |id: &str| {
            bundle
                .evidence
                .iter()
                .find(|e| e.id == id)
                .unwrap_or_else(|| panic!("{id}"))
        };
        assert_eq!(ev("CHART-LAST").display, "71,300원");
        assert_eq!(ev("CHART-LAST").grade, Grade::A);
        assert_eq!(ev("CHART-ASOF").unit, Unit::Date);
        // The setup that stood is a fact; the scenario's lines are our playbook's (grade D).
        assert_eq!(ev("CHART-S0-SETUP").grade, Grade::A);
        assert_eq!(ev("CHART-S0-ENTRY").grade, Grade::D);
        assert_eq!(ev("CHART-S0-ENTRY").display, "72,400원");
        assert_eq!(ev("CHART-BANDS").value, EvidenceValue::Number(3.0));
        let table = bundle.tables.iter().find(|t| t.id == "chart").unwrap();
        assert_eq!(table.rows.len(), 2);
        // The drawn scenario without a target says so; the pair without one says why.
        assert_eq!(blank_code(&table.rows[0].cells[4]), "NOT_STATED");
        assert_eq!(
            blank_code(&table.rows[1].cells[1]),
            "NO_V2_PACKAGE_FOR_PAIR"
        );
        assert!(
            bundle
                .inputs
                .iter()
                .any(|i| i.id == "chart" && i.status == "OK")
        );
    }

    #[test]
    fn no_setup_is_the_verdict_row_and_the_nearest_miss_its_distance() {
        let at = 10_000_000_000;
        let mut b = Builder::new("US", "AAPL", at);
        let pattern = json!({
            "rule": "desk-pattern.v1", "as_of": "2026-10-13", "last_price": "231.50",
            "levels": {"input": "ABSENT", "cause": "LEVEL_FACT_NOT_PUBLISHED"},
            "causes": [{"code": "NO_SETUP_MATCH", "number": 30, "text": "맞는 셋업 쌍 없음"}],
            "scenarios": [],
            "nearest_setup": {"code": "NEAREST_MISS", "setup": "A2", "timing": "T2",
                              "text": "돌파선을 추격 상한 넘게 지나감", "distance_atr": -0.42,
                              "entry": 228.1, "invalidation": 221.0, "hard_stop": 219.5},
            "absent_setups": [{"setup": "B1", "cause": "NO_BASE", "detail": ""}]
        });
        chart_facts(&mut b, &pattern, MarketId::Us, at);
        let bundle = b.finish().unwrap();
        let ev = |id: &str| {
            bundle
                .evidence
                .iter()
                .find(|e| e.id == id)
                .map(|e| e.display.clone())
        };
        assert_eq!(ev("CHART-NEAR-DIST").as_deref(), Some("-0.42배"));
        assert!(ev("CHART-NEAR-ENTRY").is_some());
        assert!(ev("CHART-ABSENT").is_some());
        assert!(ev("CHART-BANDS").is_none());
        let table = bundle.tables.iter().find(|t| t.id == "chart").unwrap();
        assert_eq!(table.rows[0].id, "nearest");
        assert!(
            table
                .note
                .as_deref()
                .unwrap()
                .contains("LEVEL_FACT_NOT_PUBLISHED")
        );

        // Nothing stood or came near: the verdict row keeps the table.
        let mut b = Builder::new("KR", "000001", at);
        let pattern = json!({
            "rule": "desk-pattern.v1", "as_of": "2026-10-13", "last_price": "5000",
            "levels": {"input": "ABSENT", "cause": "LEVEL_FACT_NOT_PUBLISHED"},
            "causes": [{"code": "NO_SETUP_MATCH", "number": 30, "text": "맞는 셋업 쌍 없음"}],
            "scenarios": [],
            "nearest_setup": {"code": "NO_STRUCTURE", "text": "어느 쌍의 구조도 서지 않음"}
        });
        chart_facts(&mut b, &pattern, MarketId::Kr, at);
        let bundle = b.finish().unwrap();
        let table = bundle.tables.iter().find(|t| t.id == "chart").unwrap();
        assert_eq!(table.rows[0].id, "verdict");
        let verdict = bundle
            .evidence
            .iter()
            .find(|e| e.id == "CHART-VERDICT")
            .unwrap();
        assert!(
            verdict.display.contains("NO_SETUP_MATCH"),
            "{}",
            verdict.display
        );
        assert!(
            verdict.display.contains("NO_STRUCTURE"),
            "{}",
            verdict.display
        );
    }
}
