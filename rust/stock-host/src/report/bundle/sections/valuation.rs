//! Section `valuation` (밸류에이션) and the cover's assumptions: what every multiple divides
//! (G4 — one basis, named), the multiples now and over their bands, the peers (this stock
//! first), the intrinsic value by method and scenario, the DCF and S-RIM sensitivity grids, and
//! the assumption table (layout `valuation_basis`, `multiples`, `peers`, `valuation_methods`,
//! `dcf_sensitivity`, `rim_sensitivity`, `valuation_assumptions`).

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use stock_analysis::daily_view::ViewSeries;
use stock_analysis::fiscal_calendar::period_end;
use stock_analysis::report::contract::{Cause, Grade, Row, Unit};
use stock_analysis::report::layout::grid_ids;
use stock_analysis::staging::PeriodRow;
use stock_analysis::statements::{self, Basis as Covers, Line, StatementRow};
use stock_analysis::time::date_of;
use stock_analysis::valuation::{
    BasisPeriod, CapitalInputs, DcfInputs, Figure, Gap, MethodRange, StatementFigures, basis, beta,
    cost_of_equity, dcf, ebitda, gap_pct, percentile_rank, quantile, s_rim, scenario_range,
    statement_figures, statements_scope, wacc,
};

use super::{
    Quote, amount, annual, b_id, currency, fiscal_month, local_today, period_label, price_decimals,
};
use crate::report::bundle::sources::{PEERS_MAX, Sources, statements_cutoff_day};
use crate::report::bundle::{Builder, Num, cause, row, table};
use crate::report::config::ReportConfig;

const A: Grade = Grade::A;

/// The sensitivity grids' step: rates (WACC, growth, cost of equity) in percentage points.
const RATE_STEP_PP: f64 = 0.5;
/// The S-RIM grid's step of the excess-return persistence.
const PERSISTENCE_STEP: f64 = 0.1;

/// The fair value per scenario, for the cover.
pub(super) struct Fair {
    pub(super) ids: [String; 3],
    pub(super) gaps: [Option<String>; 3],
}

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

#[allow(clippy::too_many_lines)]
pub(super) fn fill(
    b: &mut Builder,
    s: &Sources,
    periods: &[PeriodRow],
    quote: Option<&Quote>,
    config: Option<&ReportConfig>,
) -> Option<Fair> {
    let unit = currency(s.market);
    let decimals = price_decimals(s.market);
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

    // ── the basis (G4, `stock_analysis::valuation::basis`: stage 1's, the deep analysis's and
    // the desk's one definition): the price and the per-share figures every multiple divides ──
    let today = local_today(s);
    // The listed shares known at the instant (the reference history stage 1 reads), else the
    // stored analysis's count.
    let shares = s
        .shares
        .as_ref()
        .ok()
        .and_then(|list| list.iter().rev().find(|(day, _)| *day <= today))
        .map(|(_, shares)| *shares)
        .or(quote.shares);
    let basis_periods: Vec<BasisPeriod> = periods.iter().map(BasisPeriod::of).collect();
    // The full statements a reader at the instant sees (RPT-N1): the basis's TTM EPS, controlling
    // equity and treasury count, and EBITDA.
    let rows: &[StatementRow] = s.statements.as_deref().unwrap_or(&[]);
    let seen = statements::as_of(rows, statements_cutoff_day(at));
    let scope = statements_scope(mcode, &seen);
    let figures: Option<StatementFigures> = s
        .statements
        .is_ok()
        .then(|| statement_figures(mcode, scope, &seen));
    let base = basis(mcode, quote.price, shares, &basis_periods, figures.as_ref());
    let gap_cause = |g: &Gap| cause(g.code, g.detail.clone());
    let equity = latest.and_then(|p| amount(p, "total_equity"));
    let net_income = latest.and_then(|p| amount(p, "net_income"));
    let eps = base.eps.as_ref().ok().map(|f| f.value);
    let bps = base.bps.as_ref().ok().map(|f| f.value);
    let fiscal_month = fiscal_month(s);
    let figure_cell =
        |b: &mut Builder, id: &str, label: &str, figure: &Result<Figure, Gap>| match figure {
            Ok(f) => calc(
                b,
                id,
                &format!(
                    "{label} — {}{}",
                    f.basis,
                    f.caveat
                        .as_ref()
                        .map(|c| format!(" · {}", c.detail))
                        .unwrap_or_default()
                ),
                f.value,
                unit,
                decimals,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned())),
            Err(g) => Err(gap_cause(g)),
        };
    let text_cell = |b: &mut Builder,
                     id: &str,
                     label: &str,
                     text: Result<String, Cause>,
                     u: Unit|
     -> Result<String, Cause> {
        let text = text?;
        b.text(
            id.into(),
            "valuation",
            label.into(),
            &text,
            u,
            A,
            "코드 계산 (공시 재무 기간)".into(),
            None,
            at,
        )
        .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned()))
    };
    // The EPS cell cites the earnings table's fact (one fact, one id); a TTM EPS is its own.
    let eps_cell = match &base.eps {
        Ok(f) => match f.period {
            Some(i) => b_id(
                b,
                &format!("FIN-{}-EPS", period_label(&periods[i])),
                cause("FIELD_NOT_FILED", "최근 연간 EPS 가 실적 표에 없음"),
            ),
            None => calc(
                b,
                "VAL-EPS-TTM",
                &format!("기준 EPS — {}", f.basis),
                f.value,
                unit,
                decimals,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "TTM EPS")),
        },
        Err(g) => Err(gap_cause(g)),
    };
    // The balance sheet's date: its fiscal period's end (the controlling equity's own).
    let bps_on = match &base.bps {
        Ok(f) => match f.period {
            Some(i) => {
                let p = &periods[i];
                fiscal_month
                    .and_then(|m| period_end(s.market.code(), p.fiscal_year, p.fiscal_quarter, m))
                    .map(|d| d.to_string())
                    .ok_or_else(|| {
                        cause(
                            "FISCAL_MONTH_MISSING",
                            "결산월이 없어 재무상태표 날짜를 셀 수 없음",
                        )
                    })
            }
            None => figures
                .as_ref()
                .and_then(|x| x.equity_controlling.as_ref())
                .map(|equity| equity.on.clone())
                .ok_or_else(|| cause("NOT_COMPUTABLE", "지배주주 자본의 날짜 없음")),
        },
        Err(g) => Err(gap_cause(g)),
    };
    let basis_rows = vec![
        row(
            "price",
            "기준 가격 (마지막 완료 일봉 종가)",
            vec![b_id(b, "Q-CLOSE", cause("QUOTE_MISSING", "종가 없음"))],
        ),
        row(
            "price_on",
            "기준 가격 날짜",
            vec![b_id(b, "Q-ASOF", cause("QUOTE_MISSING", "종가 날짜 없음"))],
        ),
        row("eps", "기준 EPS", vec![eps_cell]),
        row(
            "eps_period",
            "EPS 기간",
            vec![text_cell(
                b,
                "VAL-EPS-PERIOD",
                "PER 의 EPS 기간",
                base.eps
                    .as_ref()
                    .map(|f| f.basis.clone())
                    .map_err(gap_cause),
                Unit::Text,
            )],
        ),
        row(
            "bps",
            "기준 BPS",
            vec![figure_cell(b, "VAL-BPS", "BPS", &base.bps)],
        ),
        row(
            "bps_on",
            "BPS 기준일",
            vec![text_cell(
                b,
                "VAL-BPS-ON",
                "BPS 기준일 (재무상태표 회계 기간 말)",
                bps_on,
                Unit::Date,
            )],
        ),
        row(
            "sps",
            "기준 주당 매출",
            vec![figure_cell(b, "VAL-SPS", "주당 매출", &base.sps)],
        ),
        row(
            "sps_period",
            "매출 기간",
            vec![text_cell(
                b,
                "VAL-SPS-PERIOD",
                "PSR 의 매출 기간",
                base.sps
                    .as_ref()
                    .map(|f| f.basis.clone())
                    .map_err(gap_cause),
                Unit::Text,
            )],
        ),
    ];
    b.table(table(
        "valuation_basis",
        "valuation",
        "배수의 기준 (가격 · 주당 값 · 기간)",
        &[
            "quote",
            "valuation",
            "financials_annual",
            "financials_quarterly",
        ],
        vec![("value".into(), "값".into())],
        basis_rows,
        Some(
            "PER = 기준 가격 ÷ 기준 EPS, PBR = ÷ BPS, PSR = ÷ 주당 매출 — 1단 분석·심층 분석·데스크와 \
             같은 정의 하나. EPS = 지배주주 TTM(직전 회계연도 + 올해 누적 − 전년 같은 누적, 공시 EPS), \
             없으면 최근 회계연도 · BPS = 지배주주 자본 ÷ 주당 수(국장: 상장주식수 − 자기주식)"
                .into(),
        ),
    ));

    // ── multiples now and over their bands ──
    let per = base.per.as_ref().ok().copied();
    let pbr = base.pbr.as_ref().ok().copied();
    let psr = base.psr.as_ref().ok().copied();
    let current: Vec<(&str, Result<String, Cause>)> = [
        ("per", "VAL-PER", "PER (기준 가격 ÷ 기준 EPS)", &base.per),
        ("pbr", "VAL-PBR", "PBR (기준 가격 ÷ BPS)", &base.pbr),
        ("psr", "VAL-PSR", "PSR (기준 가격 ÷ 주당 매출)", &base.psr),
    ]
    .into_iter()
    .map(|(rid, id, label, v)| {
        (
            rid,
            match v {
                Ok(v) => calc(b, id, label, *v, Unit::Multiple, 2)
                    .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned())),
                Err(g) => Err(gap_cause(g)),
            },
        )
    })
    .collect();
    // The bands (lead 6e 2026-10-14: computed per request, point in time): each session of the
    // window, its raw close (as traded — the view series is split-adjusted) over the figure of the
    // basis filed by that day (the fiscal year's EPS and revenue, the latest balance sheet's
    // equity); PBR and PSR with that day's listed shares (`instrument_reference`).
    let filed = |list: Vec<&PeriodRow>, field: &str, per_share: bool| -> Vec<(NaiveDate, f64)> {
        let mut out: Vec<(NaiveDate, f64)> = list
            .iter()
            .filter_map(|p| {
                let value = if per_share {
                    p.number(field)
                } else {
                    amount(p, field)
                }?;
                let day = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(p.available_ns())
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
    let (eps_filed, equity_filed, revenue_filed, net_debt_filed) = (
        filed(annual(periods, 10), "eps", true),
        filed(periods.iter().collect(), "total_equity", false),
        filed(annual(periods, 10), "revenue", false),
        filed(periods.iter().collect(), "net_debt", false),
    );
    let shares_by_day: &[(NaiveDate, f64)] = s.shares.as_deref().unwrap_or(&[]);
    // The full statements as they stood after each filing day (a value is known the day after its
    // receipt, the periods' convention): the TTM EPS, the controlling equity, the treasury count
    // and EBITDA — the bands' figures point in time.
    let mut receipt_days: Vec<i32> = rows.iter().map(|row| row.available_date).collect();
    receipt_days.sort_unstable();
    receipt_days.dedup();
    let history: Vec<(NaiveDate, StatementFigures, Option<f64>)> = receipt_days
        .iter()
        .filter_map(|day| {
            let seen = statements::as_of(rows, *day);
            let scope = statements_scope(mcode, &seen);
            Some((
                date_of(day + 1)?,
                statement_figures(mcode, scope, &seen),
                ebitda(&seen, scope).map(|(value, _)| value),
            ))
        })
        .collect();
    let stood = |day: NaiveDate| {
        history
            .iter()
            .rev()
            .find(|(known, _, _)| *known <= day)
            .map(|(_, figures, ebitda)| (figures, *ebitda))
    };
    // The per-share count of a day: its listed shares, less the treasury count known by then (KR).
    let count_on = |day: NaiveDate| -> Option<f64> {
        let listed = known_by(shares_by_day, day)?;
        let treasury = stood(day)
            .and_then(|(f, _)| f.treasury_shares.as_ref().map(|t| t.value))
            .filter(|held| s.market == stock_domain::market::MarketId::Kr && listed - held > 0.0);
        Some(listed - treasury.unwrap_or(0.0))
    };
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
            let ttm = stood(*day).and_then(|(f, _)| f.eps_ttm.as_ref().map(|t| t.value));
            let eps = ttm
                .or_else(|| known_by(&eps_filed, *day))
                .filter(|e| *e > 0.0)?;
            Some(close / eps)
        })
        .collect();
    let per_count_of = |figure_on: &dyn Fn(NaiveDate) -> Option<f64>| -> Vec<f64> {
        window
            .iter()
            .filter_map(|(day, close)| {
                let count = count_on(*day)?;
                let figure = figure_on(*day).filter(|v| *v > 0.0)?;
                Some(close * count / figure)
            })
            .collect()
    };
    let equity_on = |day: NaiveDate| {
        stood(day)
            .and_then(|(f, _)| f.equity_controlling.as_ref().map(|e| e.value))
            .or_else(|| known_by(&equity_filed, day))
    };
    let revenue_on = |day: NaiveDate| known_by(&revenue_filed, day);
    let (band_pbr, band_psr) = (per_count_of(&equity_on), per_count_of(&revenue_on));
    // EV/EBITDA: (close × the per-share count + the net debt filed by then) ÷ EBITDA known by then.
    let band_ev_ebitda: Vec<f64> = window
        .iter()
        .filter_map(|(day, close)| {
            let ebitda = stood(*day).and_then(|(_, e)| e).filter(|e| *e > 0.0)?;
            let ev = close * count_on(*day)? + known_by(&net_debt_filed, *day)?;
            Some(ev / ebitda)
        })
        .collect();
    let ebitda_now = ebitda(&seen, scope);
    let net_debt_now = known_by(&net_debt_filed, today);
    let count_now = count_on(today).or(shares);
    let ev_ebitda: Result<(f64, String), Cause> = match (ebitda_now, net_debt_now, count_now) {
        (Some((e, how)), Some(net_debt), Some(count)) if e > 0.0 => {
            Ok(((quote.price * count + net_debt) / e, how))
        }
        (Some((e, how)), ..) if e <= 0.0 => Err(cause(
            "FIGURE_NOT_POSITIVE",
            format!("EBITDA 0 이하 ({how}) — EV/EBITDA 없음"),
        )),
        (None, ..) => Err(match &s.statements {
            Err(c) => c.clone(),
            Ok(_) => cause(
                "EBITDA_NOT_FILED",
                "영업이익과 감가상각비가 함께 있는 기간이 없음 — EBITDA 없음",
            ),
        }),
        (_, None, _) => Err(cause("FIELD_NOT_FILED", "순차입금 없음 — EV 없음")),
        (_, _, None) => Err(cause("SHARES_MISSING", "주식수 없음 — EV 없음")),
        _ => Err(cause("NOT_COMPUTABLE", "EV/EBITDA 산술 범위 밖")),
    };
    let band_years = assumptions.band_years;
    let q = &assumptions.band_quantiles;
    // One band row: the current multiple, the band's min / p25 / median / p75 / max, and where
    // the current one sits in it.
    let band_row = |b: &mut Builder,
                    rid: &str,
                    name: &str,
                    current: Result<String, Cause>,
                    current_value: Option<f64>,
                    series: Result<&[f64], Cause>|
     -> Row {
        let mut cells = vec![current];
        let short = || {
            cause(
                "BAND_SHORT_HISTORY",
                format!("{name} 밴드를 만들 일봉·연간 재무가 모자람"),
            )
        };
        for (col, stat) in [
            ("MIN", 0.0),
            ("P25", 0.25),
            ("P50", 0.5),
            ("P75", 0.75),
            ("MAX", 1.0),
        ] {
            cells.push(match &series {
                Ok(series) => quantile(series, stat)
                    .and_then(|v| {
                        b.number(Num {
                            id: format!("VAL-{name}-BAND-{col}"),
                            input: "valuation_history",
                            label: format!("{name} {band_years}년 밴드 {col}"),
                            value: v,
                            unit: Unit::Multiple,
                            decimals: 1,
                            grade: A,
                            source: "코드 계산 (매 거래일 원주가 ÷ 그날까지 공시된 값)".into(),
                            available_ns: at,
                        })
                    })
                    .ok_or_else(short),
                Err(c) => Err(c.clone()),
            });
        }
        cells.push(match &series {
            Ok(series) => current_value
                .and_then(|c| percentile_rank(series, c))
                .and_then(|v| {
                    b.number(Num {
                        id: format!("VAL-{name}-PCTILE"),
                        input: "valuation_history",
                        label: format!("현재 {name} 의 {band_years}년 분위"),
                        value: v,
                        unit: Unit::Pct,
                        decimals: 0,
                        grade: A,
                        source: "코드 계산".into(),
                        available_ns: at,
                    })
                })
                .ok_or_else(short),
            Err(c) => Err(c.clone()),
        });
        row(rid, name, cells)
    };
    let mut current = current.into_iter();
    let mut take = || {
        current
            .next()
            .map(|(_, c)| c)
            .unwrap_or_else(|| Err(cause("NOT_COMPUTABLE", "배수")))
    };
    let shares_series: Result<(), Cause> = s.shares.as_ref().map(|_| ()).map_err(Clone::clone);
    let mult_rows = vec![
        band_row(b, "per", "PER", take(), per, Ok(band_per.as_slice())),
        band_row(
            b,
            "pbr",
            "PBR",
            take(),
            pbr,
            shares_series.clone().map(|()| band_pbr.as_slice()),
        ),
        band_row(
            b,
            "psr",
            "PSR",
            take(),
            psr,
            shares_series.clone().map(|()| band_psr.as_slice()),
        ),
        {
            let current = match &ev_ebitda {
                Ok((value, how)) => calc(
                    b,
                    "VAL-EV-EBITDA",
                    &format!(
                        "EV/EBITDA ((기준 가격 × 주당 수 + 순차입금) ÷ EBITDA {how}, 비지배지분 제외)"
                    ),
                    *value,
                    Unit::Multiple,
                    2,
                )
                .ok_or_else(|| cause("NOT_COMPUTABLE", "EV/EBITDA")),
                Err(c) => Err(c.clone()),
            };
            band_row(
                b,
                "ev_ebitda",
                "EV/EBITDA",
                current,
                ev_ebitda.as_ref().ok().map(|(value, _)| *value),
                shares_series.clone().map(|()| band_ev_ebitda.as_slice()),
            )
        },
    ];
    if band_per.is_empty()
        && band_pbr.is_empty()
        && band_psr.is_empty()
        && band_ev_ebitda.is_empty()
    {
        b.missing(
            "valuation_history",
            "BAND_SHORT_HISTORY",
            "밴드를 만들 원주가·연간 재무·상장주식수 이력이 모자람",
        );
    } else {
        b.ok("valuation_history");
    }
    let shares_span = match shares_by_day {
        [first, .., last] => format!(" · 상장주식수 이력 {} ~ {}", first.0, last.0),
        [only] => format!(" · 상장주식수 이력 {} 하루", only.0),
        [] => String::new(),
    };
    b.table(table(
        "multiples",
        "valuation",
        "배수 — 현재와 밴드",
        &["valuation", "valuation_history"],
        vec![
            ("current".into(), "현재".into()),
            ("min".into(), format!("{band_years}년 최저")),
            ("p25".into(), format!("{band_years}년 25%")),
            ("median".into(), format!("{band_years}년 중앙")),
            ("p75".into(), format!("{band_years}년 75%")),
            ("max".into(), format!("{band_years}년 최고")),
            ("percentile".into(), "현재 분위".into()),
        ],
        mult_rows,
        Some(format!(
            "밴드 = 최근 {band_years}년 매 거래일의 원주가(그날 체결 가격, 수정주가 아님) ÷ 그날까지 접수된 값 — \
             EPS(지배 TTM, 없으면 연간) · BPS(지배주주 자본, 없으면 자본총계 ÷ 그날 주당 수) · \
             SPS(연간 매출 ÷ 그날 주당 수) · EV/EBITDA((원주가 × 주당 수 + 순차입금) ÷ EBITDA) · \
             주당 수 = 상장주식수(국장은 − 그날까지 기재된 자기주식){shares_span}"
        )),
    ));

    // ── peers: this stock first ──
    peers(b, s, latest.map(period_label).as_deref());

    // ── the assumption table ──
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
        "가정 (값 · 출처 · 시점)",
        &["valuation"],
        vec![("value".into(), "값".into())],
        assumption_rows,
        Some(format!(
            "가정 판본 {}. [U] = 데이터로 정하지 못한 값: 타인자본 가산 {}%p, 성장률 범위 {}~{}%, 시나리오 이동(성장 ±{}%p, WACC ∓{}%p), RIM 지속계수 {}/{}/{}, 밴드 분위 {}/{}/{}, 민감도 칸 간격 {RATE_STEP_PP}%p · 지속계수 {PERSISTENCE_STEP}",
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

    // ── intrinsic value by method and scenario ──
    let mut methods: Vec<MethodRange> = Vec::new();
    let mut method_rows = Vec::new();
    let mut put =
        |b: &mut Builder, rid: &str, method: &str, label: &str, values: [Result<f64, Cause>; 3]| {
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
                            decimals,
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
            method_rows.push(row(rid, label, ids));
        };
    let fcf = latest.and_then(|p| amount(p, "free_cash_flow"));
    let net_debt = latest.and_then(|p| {
        amount(p, "net_debt").or_else(|| {
            let cash = amount(p, "cash_and_equivalents").unwrap_or(0.0)
                + amount(p, "short_term_financial_assets").unwrap_or(0.0);
            debt.map(|d| d - cash)
        })
    });
    let dcf_at = |wacc_rate: f64, growth_pct: f64, terminal: f64| match (fcf, count_now, net_debt) {
        (Some(fcf), Some(shares), Some(net_debt)) => dcf(&DcfInputs {
            fcff: fcf,
            growth: growth_pct / 100.0,
            years: assumptions.dcf_years,
            terminal_growth: terminal / 100.0,
            wacc: wacc_rate,
            net_debt,
            shares,
        })
        .map_err(|gap| cause(gap.code, gap.detail)),
        _ => Err(cause("DCF_INPUT_MISSING", "FCF·주식수·순차입금 중 없음")),
    };
    let dcf_missing = || {
        if rf.is_err() {
            cause(
                "RISK_FREE_MISSING",
                "무위험금리가 없어 WACC 를 계산하지 않음",
            )
        } else {
            cause(
                "DCF_INPUT_MISSING",
                "FCF·성장률·WACC·영구성장률·주식수·순차입금 중 없음",
            )
        }
    };
    let dcf_values = ["bear", "base", "bull"].map(|scen| {
        let shift = match scen {
            "bear" => assumptions.dcf_scenarios.bear,
            "base" => assumptions.dcf_scenarios.base,
            _ => assumptions.dcf_scenarios.bull,
        };
        match (growth, w, g) {
            (Some(growth), Some(w), Some(g)) => dcf_at(
                w + shift.wacc_shift_pct / 100.0,
                growth + shift.growth_shift_pct,
                g,
            ),
            _ => Err(dcf_missing()),
        }
    });
    put(b, "dcf", "DCF", "DCF (FCF 2단계)", dcf_values);
    // S-RIM on the parent's figures where the full statements state them (G4's basis): B₀ = the
    // latest controlling equity, ROE = the latest fiscal year's controlling net income over that
    // year end's controlling equity; else the filed periods' (with non-controlling interests).
    let parent_year = seen
        .iter()
        .filter(|row| {
            row.line == Line::NetIncomeControlling
                && row.scope == scope
                && row.basis == Covers::FiledAnnual
        })
        .max_by_key(|row| row.period_end)
        .and_then(|ni| {
            let eq = seen.iter().find(|row| {
                row.line == Line::EquityControlling
                    && row.scope == scope
                    && row.basis == Covers::Balance
                    && row.fiscal_quarter.is_none()
                    && row.period_end == ni.period_end
            })?;
            (eq.value > 0.0).then(|| ni.value / eq.value)
        });
    let (equity, roe) = match (
        figures.as_ref().and_then(|f| f.equity_controlling.as_ref()),
        parent_year,
    ) {
        (Some(b0), Some(roe)) => (Some(b0.value), Some(roe)),
        _ => (
            equity,
            match (net_income, equity) {
                (Some(ni), Some(eq)) if eq > 0.0 => Some(ni / eq),
                _ => None,
            },
        ),
    };
    let rim_at = |ke: f64, omega: f64| match (equity, roe, count_now) {
        (Some(eq), Some(roe), Some(sh)) => {
            s_rim(eq, roe, ke, omega, sh).map_err(|gap| cause(gap.code, gap.detail))
        }
        _ => Err(cause("RIM_INPUT_MISSING", "자본·ROE·주식수 중 없음")),
    };
    let rim_missing = || {
        if rf.is_err() {
            cause(
                "RISK_FREE_MISSING",
                "무위험금리가 없어 자기자본비용을 계산하지 않음",
            )
        } else {
            cause("RIM_INPUT_MISSING", "자기자본비용이 없음")
        }
    };
    let p = &assumptions.rim_persistence;
    let rim_values = [p.bear, p.base, p.bull].map(|omega| match ke {
        Some(ke) => rim_at(ke, omega),
        None => Err(rim_missing()),
    });
    put(b, "srim", "SRIM", "S-RIM (잔여이익)", rim_values);
    // The bands applied to the current per-share figures.
    let band_of = |series: &[f64]| [q.bear, q.base, q.bull].map(|p| quantile(series, p));
    let per_band = band_of(band_per.as_slice()).map(|v| match (v, eps) {
        (Some(v), Some(e)) if e > 0.0 => Ok(v * e),
        _ => Err(cause(
            "BAND_SHORT_HISTORY",
            "PER 밴드 또는 양(+)의 EPS 없음",
        )),
    });
    put(b, "per_band", "PERBAND", "PER 밴드 × EPS", per_band);
    let pbr_band = band_of(band_pbr.as_slice()).map(|v| match (v, bps, &s.shares) {
        (_, _, Err(c)) => Err(c.clone()),
        (Some(v), Some(bps), _) if bps > 0.0 => Ok(v * bps),
        _ => Err(cause(
            "BAND_SHORT_HISTORY",
            "PBR 밴드 또는 양(+)의 BPS 없음",
        )),
    });
    put(b, "pbr_band", "PBRBAND", "PBR 밴드 × BPS", pbr_band);
    let range = scenario_range(&methods).ok();
    b.table(table(
        "valuation_methods",
        "valuation",
        "내재가치 — 방법별 주당가치",
        &["valuation", "valuation_history"],
        vec![
            ("bear".into(), "약세".into()),
            ("base".into(), "기본".into()),
            ("bull".into(), "강세".into()),
        ],
        method_rows,
        Some(
            "DCF: FCF = 영업현금흐름 − 설비투자(이자 가산 없음), 시나리오마다 성장률·WACC 이동. S-RIM: \
             지속계수 bear/base/bull. 밴드: 밴드 분위 × 최근 EPS·BPS. 적정가 = 값을 낸 방법들의 \
             시나리오별 중앙값"
                .into(),
        ),
    ));

    // ── sensitivity grids ──
    let steps: Vec<i32> = (-2..=2).collect();
    let row_ids = grid_ids('r', 5);
    let col_ids = grid_ids('c', 5);
    let grid = |b: &mut Builder,
                id: &str,
                prefix: &str,
                title: &str,
                rows_of: &dyn Fn(i32) -> Option<(f64, String)>,
                cols_of: &dyn Fn(i32) -> Option<(f64, String)>,
                value: &dyn Fn(f64, f64) -> Result<f64, Cause>,
                missing: &dyn Fn() -> Cause| {
        let columns: Vec<(String, String)> = steps
            .iter()
            .zip(&col_ids)
            .map(|(k, cid)| {
                (
                    cid.clone(),
                    cols_of(*k).map_or_else(|| cid.clone(), |(_, l)| l),
                )
            })
            .collect();
        let mut out = Vec::new();
        for (r, rid) in steps.iter().zip(&row_ids) {
            let label = rows_of(*r).map_or_else(|| rid.clone(), |(_, l)| l);
            let cells = steps
                .iter()
                .zip(&col_ids)
                .map(|(c, cid)| match (rows_of(*r), cols_of(*c)) {
                    (Some((rv, _)), Some((cv, _))) => value(rv, cv).and_then(|v| {
                        b.number(Num {
                            id: format!(
                                "VAL-{prefix}-{}-{}",
                                rid.to_ascii_uppercase(),
                                cid.to_ascii_uppercase()
                            ),
                            input: "valuation",
                            label: format!(
                                "{title} {label} · {}",
                                cols_of(*c).map(|x| x.1).unwrap_or_default()
                            ),
                            value: v,
                            unit,
                            decimals,
                            grade: Grade::D,
                            source: "코드 계산 (가정 표의 값, 칸마다 한 축만 이동)".into(),
                            available_ns: at,
                        })
                        .ok_or_else(|| cause("NOT_COMPUTABLE", title.to_owned()))
                    }),
                    _ => Err(missing()),
                })
                .collect();
            out.push(row(rid, &label, cells));
        }
        b.table(table(
            id,
            "valuation",
            title,
            &["valuation"],
            columns,
            out,
            Some(format!(
                "가운데 칸(r0·c0) = 기본 가정. 칸 간격 [U]: 금리 {RATE_STEP_PP}%p, 지속계수 {PERSISTENCE_STEP}"
            )),
        ));
    };
    let base_growth = growth.map(|v| v + assumptions.dcf_scenarios.base.growth_shift_pct);
    let base_wacc = w.map(|v| v + assumptions.dcf_scenarios.base.wacc_shift_pct / 100.0);
    grid(
        b,
        "dcf_sensitivity",
        "DCF",
        "DCF 민감도 — WACC × 영구성장률 (주당가치)",
        &|k| {
            base_wacc.map(|w| {
                let v = w + f64::from(k) * RATE_STEP_PP / 100.0;
                (v, format!("WACC {:.2}%", v * 100.0))
            })
        },
        &|k| {
            g.map(|g| {
                let v = g + f64::from(k) * RATE_STEP_PP;
                (v, format!("g {v:.2}%"))
            })
        },
        &|wacc_rate, terminal| match base_growth {
            Some(growth) => dcf_at(wacc_rate, growth, terminal),
            None => Err(dcf_missing()),
        },
        &dcf_missing,
    );
    grid(
        b,
        "rim_sensitivity",
        "RIM",
        "S-RIM 민감도 — 자기자본비용 × 초과이익 지속계수 (주당가치)",
        &|k| {
            ke.map(|ke| {
                let v = ke + f64::from(k) * RATE_STEP_PP / 100.0;
                (v, format!("ke {:.2}%", v * 100.0))
            })
        },
        &|k| {
            let v = (p.base + f64::from(k) * PERSISTENCE_STEP).clamp(0.0, 1.0);
            Some((v, format!("ω {v:.1}")))
        },
        &|ke, omega| rim_at(ke, omega),
        &rim_missing,
    );
    b.ok("valuation");

    // ── the fair value per scenario, for the cover ──
    let range = range?;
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
        ids.push(calc(
            b,
            &format!("VAL-FAIR-{scen}"),
            &format!("적정가 {scen} (방법 {}개 중앙값)", range.methods),
            *v,
            unit,
            decimals,
        ));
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
    }
    match [ids[0].clone(), ids[1].clone(), ids[2].clone()] {
        [Some(bear), Some(base), Some(bull)] => Some(Fair {
            ids: [bear, base, bull],
            gaps,
        }),
        _ => None,
    }
}

/// The peers table: this stock first (its own facts, cited by their ids), then the same sector's
/// stage-1 instruments, nearest market cap first.
fn peers(b: &mut Builder, s: &Sources, latest: Option<&str>) {
    let unit = currency(s.market);
    let peers = match &s.peers {
        Ok(peers) => peers,
        Err(c) => {
            b.missing("peers", &c.code, c.detail.clone());
            return;
        }
    };
    if let Some(date) = &s.peers_as_of {
        b.text(
            "PEER-ASOF".into(),
            "peers",
            "피어 값 기준일 (1단 분석 스냅샷, 현재값)".into(),
            date,
            Unit::Date,
            A,
            "1단 분석 스냅샷".into(),
            None,
            s.as_of_ns,
        );
    }
    let own = |id: String, why: &str| b_id(b, &id, cause("NOT_COMPUTABLE", why.to_owned()));
    let latest = latest.unwrap_or("");
    let mut rows = vec![row(
        &s.symbol,
        "이 종목",
        vec![
            own("Q-MCAP".into(), "시가총액 없음"),
            own("VAL-PER".into(), "PER 없음"),
            own("VAL-PBR".into(), "PBR 없음"),
            own("VAL-PSR".into(), "PSR 없음"),
            own(format!("FIN-{latest}-ROE"), "ROE 없음"),
            own(format!("FIN-{latest}-OPM"), "영업이익률 없음"),
            own(format!("FIN-{latest}-REVENUE_YOY_PCT"), "매출 YoY 없음"),
        ],
    )];
    for peer in peers.iter().take(PEERS_MAX) {
        let mut cells = Vec::new();
        for (key, v, u, d) in [
            ("MARKET_CAP", peer.market_cap, unit, 0),
            ("PER", peer.per, Unit::Multiple, 1),
            ("PBR", peer.pbr, Unit::Multiple, 2),
            ("PSR", peer.psr, Unit::Multiple, 2),
            ("ROE", peer.roe, Unit::Pct, 1),
            ("OPM", peer.operating_margin, Unit::Pct, 1),
            ("REVENUE_YOY", peer.revenue_yoy, Unit::Pct, 1),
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
                .ok_or_else(|| cause("PEER_FIELD_MISSING", format!("{} {key} 없음", peer.name))),
            );
        }
        rows.push(row(&peer.symbol, &peer.name, cells));
    }
    b.ok("peers");
    b.table(table(
        "peers",
        "valuation",
        "피어 비교 (첫 행 = 이 종목)",
        &["peers", "valuation", "quote", "financials_annual"],
        vec![
            ("market_cap".into(), "시가총액".into()),
            ("per".into(), "PER".into()),
            ("pbr".into(), "PBR".into()),
            ("psr".into(), "PSR".into()),
            ("roe".into(), "ROE".into()),
            ("operating_margin".into(), "영업이익률".into()),
            ("revenue_yoy".into(), "매출 YoY".into()),
        ],
        rows,
        Some(format!(
            "업종 키 {} 의 1단 분석 종목 중 시가총액이 가까운 순 {}개 · 1단 스냅샷 {} 의 현재값 — 피어 밴드가 아니라 현재값 비교",
            s.sector_key.as_deref().unwrap_or("-"),
            PEERS_MAX,
            s.peers_as_of
                .as_deref()
                .unwrap_or("(스냅샷이 날짜 필드를 싣지 않음)")
        )),
    ));
}
