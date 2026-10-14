//! Section `earnings` (실적): the annual and quarterly results with their margins and growth,
//! the consensus and how it moved, the surprises (layout `earnings_annual`,
//! `earnings_quarterly`, `consensus_revisions`, `earnings_surprises`).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde_json::Value;
use stock_analysis::report::contract::{Cause, Grade, Row, Unit};
use stock_analysis::staging::PeriodRow;

use super::{
    amount, annual, computed_cell, currency, doc_array, doc_at, doc_number, num_of,
    period_available_ns, period_cell, period_label, price_decimals, prior_year, quarters, str_of,
    unnumbered_quarters,
};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, Num, cause, row, table};

/// The consensus estimates by fiscal year and their revision history are `consensus.v1` (N3).
const ESTIMATES_NOT_PRODUCED: &str = "CONSENSUS_ESTIMATES_NOT_PRODUCED";
const HISTORY_NOT_PRODUCED: &str = "CONSENSUS_HISTORY_NOT_PRODUCED";

pub(super) fn fill(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
    results(b, s, periods);
    consensus(b, s);
    let mut surprises = table(
        "earnings_surprises",
        "earnings",
        "실적 서프라이즈 (분기)",
        &["consensus", "financials_quarterly"],
        surprise_columns(),
        Vec::new(),
        None,
    );
    surprises.blank = Some(cause(
        "SURPRISE_NOT_PRODUCED",
        "발표 직전 컨센서스 대비 분기 실적(consensus.v1, N3)이 아직 없음",
    ));
    b.table(surprises);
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
fn results(b: &mut Builder, s: &Sources, periods: &[PeriodRow]) {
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
            quarters(periods, 8),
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
            .map(|p| period_cell(b, p, input, "eps", "EPS", unit, price_decimals(s.market)))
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
                    available_ns: period_available_ns(p),
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", "EPS YoY"))
            })
            .collect();
        rows.push(row("eps_yoy", "EPS YoY", eps_yoy));
        let mut note = "공시 재무(연결 우선), 금액은 기본 통화 단위로 환산, 비율은 코드 계산 · \
                        전망(E) 열은 연도별 컨센서스(consensus.v1, N3) 뒤"
            .to_owned();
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

/// The consensus now: target prices, firms and opinions; its history is N3.
fn consensus(b: &mut Builder, s: &Sources) {
    let unit = currency(s.market);
    let Ok(doc) = &s.doc else {
        b.missing("consensus", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    let at = doc_at(s);
    let history = || {
        Err(cause(
            HISTORY_NOT_PRODUCED,
            "전망치 as-of 이력(consensus.v1, N3)이 아직 없음",
        ))
    };
    let estimate = |label: &str| {
        Err::<String, Cause>(cause(
            ESTIMATES_NOT_PRODUCED,
            format!("{label} — 연도별 전망치(consensus.v1, N3)가 아직 없음"),
        ))
    };
    let mut rows = Vec::new();
    let mut known = 0;
    for (rid, label) in [
        ("revenue_fy1", "올해 매출 전망"),
        ("operating_profit_fy1", "올해 영업이익 전망"),
        ("eps_fy1", "올해 EPS 전망"),
        ("eps_fy2", "내년 EPS 전망"),
    ] {
        let mut cells = vec![estimate(label)];
        cells.extend((0..4).map(|_| history()));
        rows.push(row(rid, label, cells));
    }
    for (rid, key, label) in [
        ("target_price_avg", "target_price_avg", "목표가 평균"),
        ("target_price_high", "target_price_high", "목표가 최고"),
        ("target_price_low", "target_price_low", "목표가 최저"),
    ] {
        let now = doc_number(doc, &["consensus", key])
            .and_then(|v| {
                b.number(Num {
                    id: format!("CON-{}-NOW", rid.to_ascii_uppercase()),
                    input: "consensus",
                    label: label.into(),
                    value: v,
                    unit,
                    decimals: price_decimals(s.market),
                    grade: Grade::B,
                    source: "증권사 컨센서스 (저장 분석)".into(),
                    available_ns: at,
                })
            })
            .ok_or_else(|| cause("CONSENSUS_MISSING", format!("{label} 없음")));
        known += usize::from(now.is_ok());
        let mut cells = vec![now];
        cells.extend((0..4).map(|_| history()));
        rows.push(row(rid, label, cells));
    }
    let firms = doc_number(doc, &["consensus", "target_firm_count"])
        .or_else(|| doc_number(doc, &["consensus", "firm_count"]))
        .and_then(|v| {
            b.number(Num {
                id: "CON-FIRMS-NOW".into(),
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
    known += usize::from(firms.is_ok());
    let not_a_rate = || Err(cause("NOT_APPLICABLE", "의견 수에는 변화율을 쓰지 않음"));
    rows.push(row(
        "firms",
        "증권사 수",
        vec![firms, history(), history(), history(), not_a_rate()],
    ));
    // Opinion counts: US = the provider's monthly recommendation counts (their own history);
    // KR = each firm's latest opinion in the stored window.
    let counts = opinion_counts(doc);
    for (rid, label) in [
        ("buy", "매수 의견"),
        ("hold", "중립 의견"),
        ("sell", "매도 의견"),
    ] {
        let mut cells = Vec::new();
        for (col, back) in [("NOW", 0usize), ("W1", usize::MAX), ("M1", 1), ("M3", 3)] {
            let value = match (&counts, back) {
                (_, usize::MAX) => Err(cause(
                    "NOT_APPLICABLE",
                    "의견 수 원천은 주 단위 이력이 없음 (월 단위)",
                )),
                (Counts::Monthly(months), back) => months
                    .get(back)
                    .map(|(period, c)| (format!("{label} ({period})"), c.of(rid)))
                    .ok_or_else(|| cause(HISTORY_NOT_PRODUCED, format!("{back}개월 전 집계 없음"))),
                (Counts::Latest(c), 0) => Ok((label.to_owned(), c.of(rid))),
                (Counts::Latest(_), _) => Err(cause(
                    HISTORY_NOT_PRODUCED,
                    "증권사 의견의 as-of 이력(consensus.v1, N3)이 아직 없음",
                )),
                (Counts::None(c), _) => Err(c.clone()),
            };
            cells.push(value.and_then(|(text, n)| {
                b.number(Num {
                    id: format!("CON-{}-{col}", rid.to_ascii_uppercase()),
                    input: "consensus",
                    label: text,
                    value: n as f64,
                    unit: Unit::Count,
                    decimals: 0,
                    grade: Grade::B,
                    source: match &counts {
                        Counts::Monthly(_) => "증권사 투자의견 월별 집계 (Finnhub)".into(),
                        _ => "증권사별 최근 투자의견 (저장 분석 opinions)".into(),
                    },
                    available_ns: at,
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

/// Buy / hold / sell counts.
#[derive(Clone, Copy, Default)]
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
}

enum Counts {
    /// Newest month first: (period, counts).
    Monthly(Vec<(String, OpinionCount)>),
    /// The latest opinion of each firm.
    Latest(OpinionCount),
    /// Why none.
    None(Cause),
}

fn opinion_counts(doc: &serde_json::Map<String, Value>) -> Counts {
    let monthly: Vec<(String, OpinionCount)> = doc_array(doc, &["consensus", "recommendations"])
        .iter()
        .filter_map(|r| {
            let n = |k: &str| num_of(r, k).map_or(0, |v| v.max(0.0) as u32);
            let period = str_of(r, "period");
            (!period.is_empty()).then(|| {
                (
                    period.to_owned(),
                    OpinionCount {
                        buy: n("strong_buy") + n("buy"),
                        hold: n("hold"),
                        sell: n("sell") + n("strong_sell"),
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
    // The firms' own words (KIS `invt_opnn`: BUY, 매수, Trading Buy, 비중확대, 중립, Hold, ...);
    // an unrated firm is not counted.
    let mut c = OpinionCount::default();
    for (_, opinion) in latest.values() {
        let o = opinion.trim().to_uppercase();
        let has = |words: &[&str]| words.iter().any(|w| o.contains(w));
        if has(&["NOT RATED", "N/R", "투자의견없음", "없음"]) || o == "NR" {
            continue;
        }
        if has(&[
            "UNDERPERFORM",
            "UNDERWEIGHT",
            "SELL",
            "REDUCE",
            "매도",
            "비중축소",
        ]) {
            c.sell += 1;
        } else if has(&[
            "BUY",
            "OUTPERFORM",
            "OVERWEIGHT",
            "ACCUMULATE",
            "매수",
            "비중확대",
        ]) {
            c.buy += 1;
        } else {
            c.hold += 1;
        }
    }
    Counts::Latest(c)
}
