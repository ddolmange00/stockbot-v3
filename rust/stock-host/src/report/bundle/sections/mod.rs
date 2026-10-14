//! The bundle's evidence and tables per report section (`plan/impl/COMPANY-REPORT.md` §1, §1-1,
//! §2), computed from [`Sources`] — every number by code, every gap with its cause — in the
//! report's layout (`stock_analysis::report::layout`): each section its own module, each table
//! the layout's rows and columns, so [`super::Builder::finish`]'s conformance check passes
//! without shaping having to invent a row.
//!
//! The order of [`fill`] is the order facts are made in: a table may cite a fact another
//! section made (one fact, one id — the cover cites the valuation's PER, the peers' first row
//! the quote's market cap), so a section runs after the sections whose facts it cites.

mod business;
mod calendar;
mod chart;
mod cover;
mod dilution;
mod earnings;
mod ksd;
mod market;
mod risks;
mod shareholder;
mod statements;
mod valuation;

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};
use stock_analysis::daily_view::ViewSeries;
use stock_analysis::report::contract::{Cause, Grade, Unit};
use stock_analysis::staging::PeriodRow;
use stock_domain::market::MarketId;

use super::sources::Sources;
use super::{Builder, Num, cause};
use crate::report::config::ReportConfig;

const A: Grade = Grade::A;

fn currency(market: MarketId) -> Unit {
    match market {
        MarketId::Kr => Unit::Krw,
        MarketId::Us => Unit::Usd,
    }
}

/// Decimals a per-share price is stated with in `market`.
fn price_decimals(market: MarketId) -> u32 {
    match market {
        MarketId::Kr => 0,
        MarketId::Us => 2,
    }
}

/// The build instant's date in the market's own calendar (a deadline, a key date and a listed
/// share count are the market's days — KST, New York).
fn local_today(s: &Sources) -> chrono::NaiveDate {
    stock_data::calendar::session::local_datetime(
        s.as_of_ns,
        stock_data::calendar::session::market_tz(s.market),
    )
    .date_naive()
}

/// The fiscal year's last month (1–12) the stored analysis states (`identity.fiscal_month`).
fn fiscal_month(s: &Sources) -> Option<u32> {
    let doc = s.doc.as_ref().ok()?;
    doc_path(doc, &["identity", "fiscal_month"])
        .and_then(Value::as_u64)
        .and_then(|m| u32::try_from(m).ok())
        .filter(|m| (1..=12).contains(m))
}

/// A period's column id: `2025A`, `2025Q2`.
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

/// A flow measured over the period (it needs a three-month basis in a quarterly column).
fn flow(field: &str) -> bool {
    !field.ends_with("_pct")
        && field != "interest_coverage"
        && !matches!(
            field,
            "total_assets"
                | "total_liabilities"
                | "total_equity"
                | "capital_stock"
                | "cash_and_equivalents"
                | "short_term_financial_assets"
                | "short_term_borrowings"
                | "bonds_payable"
                | "long_term_borrowings"
                | "net_debt"
        )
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

fn num_of(value: &Value, key: &str) -> Option<f64> {
    value
        .get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
}

/// The instant the deep document's items are known at (its cut, never after the bundle's).
fn doc_at(s: &Sources) -> i64 {
    s.doc_cutoff_ns.unwrap_or(s.as_of_ns).min(s.as_of_ns)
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
    earnings::fill(b, s, &periods);
    statements::fill(b, s, &periods);
    business::fill(b, s);
    let fair = valuation::fill(b, s, &periods, quote.as_ref(), config.as_ref());
    shareholder::fill(b, s, &periods, quote.as_ref());
    cover::fill(b, s, quote.as_ref(), fair);
    dilution::fill(b, s);
    market::fill(b, s);
    chart::fill(b, s);
    calendar::fill(b, s);
    risks::fill(b, s);
}

/// The last close and the share count every per-share figure divides by.
struct Quote {
    price: f64,
    shares: Option<f64>,
}

fn last_bars(series: &ViewSeries, n: usize) -> &[f64] {
    let from = series.close.len().saturating_sub(n);
    &series.close[from..]
}

/// The quote facts: the last close and its day, the 52-week range, the shares, the market cap
/// and the 20-session value traded.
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
    b.number(Num {
        id: "Q-CLOSE".into(),
        input: "quote",
        label: format!("종가 ({day})"),
        value: last,
        unit,
        decimals: price_decimals(s.market),
        grade: A,
        source: "lake D1 (수정주가 보기)".into(),
        available_ns: at,
    })?;
    b.text(
        "Q-ASOF".into(),
        "quote",
        "기준 가격 날짜 (마지막 완료 일봉)".into(),
        &day,
        Unit::Date,
        A,
        "lake D1".into(),
        None,
        at,
    );
    let year = last_bars(own, 252);
    let (high, low) = year
        .iter()
        .fold((f64::MIN, f64::MAX), |(h, l), v| (h.max(*v), l.min(*v)));
    for (id, label, v, u, d) in [
        (
            "Q-52W-HIGH",
            "52주 최고 종가",
            high,
            unit,
            price_decimals(s.market),
        ),
        (
            "Q-52W-LOW",
            "52주 최저 종가",
            low,
            unit,
            price_decimals(s.market),
        ),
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
    // Value traded: the 20 sessions' turnover where stated, else close × volume.
    let n = own.close.len();
    let from = n.saturating_sub(20);
    if n - from == 20 {
        let traded: f64 = (from..n)
            .map(|i| {
                own.turnover
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or(own.close[i] * own.volume.get(i).copied().unwrap_or(0.0))
            })
            .sum::<f64>()
            / 20.0;
        b.number(Num {
            id: "Q-VALUE-20D".into(),
            input: "quote",
            label: "20거래일 평균 거래대금".into(),
            value: traded,
            unit,
            decimals: 0,
            grade: A,
            source: "lake D1 거래대금 (없으면 종가 × 거래량, 코드 계산)".into(),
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
            available_ns: doc_at(s),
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
        shares,
    })
}

/// The filed periods known at the instant, the latest revision of each.
fn pit_periods(s: &Sources) -> Vec<PeriodRow> {
    let mut by_key: BTreeMap<(String, i32, Option<i32>), PeriodRow> = BTreeMap::new();
    for p in &s.periods {
        if p.available_ns() > s.as_of_ns {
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

/// The last `n` quarters. A quarterly row states its quarter (the period contract); one that
/// does not has no column id and is left out, counted by [`unnumbered_quarters`].
fn quarters(periods: &[PeriodRow], n: usize) -> Vec<&PeriodRow> {
    let mut out: Vec<&PeriodRow> = periods
        .iter()
        .filter(|p| p.period_type == "QUARTERLY" && p.fiscal_quarter.is_some())
        .collect();
    out.sort_by_key(|p| (p.fiscal_year, p.fiscal_quarter));
    let from = out.len().saturating_sub(n);
    out[from..].to_vec()
}

/// Quarterly rows without a quarter number (a period-contract breach [`quarters`] leaves out).
fn unnumbered_quarters(periods: &[PeriodRow]) -> usize {
    periods
        .iter()
        .filter(|p| p.period_type == "QUARTERLY" && p.fiscal_quarter.is_none())
        .count()
}

fn is_3m(p: &PeriodRow) -> bool {
    p.income_basis.as_deref() == Some("QUARTER_3M")
}

/// The same period a year before `p` (the same quarter for a quarter), when filed.
fn prior_year<'a>(periods: &'a [PeriodRow], p: &PeriodRow) -> Option<&'a PeriodRow> {
    periods.iter().find(|q| {
        q.period_type == p.period_type
            && q.fiscal_year == p.fiscal_year - 1
            && q.fiscal_quarter == p.fiscal_quarter
    })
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
    if input == "financials_quarterly" && flow(field) && !is_3m(p) {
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
    // One fact, one id: a field of a period another table already states is cited, not restated.
    let id = format!("FIN-{}-{}", period_label(p), field.to_ascii_uppercase());
    if b.ids.contains(&id) {
        return Ok(id);
    }
    b.number(Num {
        id,
        input,
        label: format!("{} {label}", period_label(p)),
        value: v,
        unit,
        decimals,
        grade: A,
        source: format!("{} {}", p.source_id, p.source_revision),
        available_ns: p.available_ns(),
    })
    .ok_or_else(|| {
        cause(
            "FIELD_NOT_FILED",
            format!("{} {label} 없음", period_label(p)),
        )
    })
}

/// A computed ratio cell (`num / den`, × 100 for a percentage) under `FIN-<period>-<id>`.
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
    let id = format!("FIN-{}-{id}", period_label(p));
    if b.ids.contains(&id) {
        return Ok(id);
    }
    b.number(Num {
        id,
        input,
        label: format!("{} {label}", period_label(p)),
        value: v,
        unit,
        decimals: if unit == Unit::Pct { 1 } else { 2 },
        grade: A,
        source: "공시 재무에서 코드 계산".into(),
        available_ns: p.available_ns(),
    })
    .ok_or_else(|| cause("NOT_COMPUTABLE", format!("{} {label}", period_label(p))))
}

/// Why a governance axis of the stored analysis (`governance.<axis>`) gives a table no rows: the
/// producer's own reason (`governance.blank_reasons`), else no such filing in its window.
fn governance_none(doc: &Map<String, Value>, axis: &str, what: &str) -> Cause {
    let Some(governance) = doc.get("governance").filter(|g| g.is_object()) else {
        return cause(
            "GOVERNANCE_MISSING",
            format!("{what} — 저장 분석에 지배구조·자본거래 항목이 없음"),
        );
    };
    let stated = governance
        .get("blank_reasons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
        .find(|pair| pair.first().and_then(Value::as_str) == Some(axis))
        .and_then(|pair| pair.get(1).and_then(Value::as_str));
    match stated {
        Some(reason) => cause("GOVERNANCE_AXIS_BLANK", format!("{what} — {reason}")),
        None => {
            let window = match (
                str_of(governance, "window_start"),
                str_of(governance, "window_end"),
            ) {
                ("", "") => "조회창(미표기)".to_owned(),
                (from, to) => format!("조회창 {from} ~ {to}"),
            };
            cause(
                "NONE_FILED_IN_WINDOW",
                format!("{what} — {window} 에 해당 공시 없음"),
            )
        }
    }
}

/// An evidence id already in the bundle, or why not.
fn b_id(b: &Builder, id: &str, why: Cause) -> Result<String, Cause> {
    if b.ids.contains(id) {
        Ok(id.to_owned())
    } else {
        Err(why)
    }
}
