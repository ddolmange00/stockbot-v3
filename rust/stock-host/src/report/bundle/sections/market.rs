//! Section `market` (수급·시장): returns over the standard windows against the market and the
//! sector, the investors' net buying (KR), and shorting, lending and credit (layout
//! `price_performance`, `flows`, `positioning`; the chart's tables are [`super::chart`]).

use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use stock_analysis::daily_view::ViewSeries;
use stock_analysis::report::contract::{Cause, Grade, Unit};
use stock_domain::market::MarketId;

use super::{currency, doc_array, doc_at, doc_path, num_of, str_of};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, Num, cause, row, table};

const A: Grade = Grade::A;

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    performance(b, s);
    if s.market == MarketId::Kr {
        flows(b, s);
    }
    positioning(b, s);
}

/// The close of `series` on `day` or the session before it.
fn close_on_or_before(series: &ViewSeries, day: NaiveDate) -> Option<f64> {
    let at = series.days.partition_point(|d| *d <= day);
    at.checked_sub(1).map(|i| series.close[i])
}

/// The return of `series` from `start` to `end` (sessions on or before each), %.
fn ret(series: &ViewSeries, start: NaiveDate, end: NaiveDate) -> Option<f64> {
    let (a, z) = (
        close_on_or_before(series, start)?,
        close_on_or_before(series, end)?,
    );
    (a > 0.0).then(|| (z / a - 1.0) * 100.0)
}

fn performance(b: &mut Builder, s: &Sources) {
    let series = match &s.series {
        Ok(series) => series,
        Err(c) => {
            b.missing("sector", &c.code, c.detail.clone());
            return;
        }
    };
    let Some(own) = series.get(&s.symbol).filter(|v| !v.days.is_empty()) else {
        return;
    };
    let index = series.get(&s.market_index);
    let sector = s.sector_index.as_ref().ok().and_then(|id| series.get(id));
    let n = own.days.len();
    let end = own.days[n - 1];
    let windows: [(&str, &str, Option<NaiveDate>); 6] = [
        ("w1", "1주", n.checked_sub(6).map(|i| own.days[i])),
        ("m1", "1개월", n.checked_sub(22).map(|i| own.days[i])),
        ("m3", "3개월", n.checked_sub(64).map(|i| own.days[i])),
        ("m6", "6개월", n.checked_sub(127).map(|i| own.days[i])),
        ("y1", "1년", n.checked_sub(253).map(|i| own.days[i])),
        (
            "ytd",
            "연초 이후",
            NaiveDate::from_ymd_opt(end.year() - 1, 12, 31)
                .filter(|last_year_end| own.days[0] <= *last_year_end),
        ),
    ];
    let short = |label: &str| cause("BARS_SHORT", format!("{label} 창을 덮을 일봉이 모자람"));
    let mut rows = Vec::new();
    for (rid, label, start) in windows {
        let own_ret = start.and_then(|start| ret(own, start, end));
        let number = |b: &mut Builder,
                      id: &str,
                      what: String,
                      value: Option<f64>,
                      unit: Unit,
                      input: &str| {
            value
                .and_then(|v| {
                    b.number(Num {
                        id: id.into(),
                        input,
                        label: what,
                        value: v,
                        unit,
                        decimals: 1,
                        grade: A,
                        source: "lake D1 (코드 계산)".into(),
                        available_ns: s.as_of_ns,
                    })
                })
                .ok_or_else(|| short(label))
        };
        let up = rid.to_ascii_uppercase();
        let vs = |other: Option<&ViewSeries>| match (start, other, own_ret) {
            (Some(start), Some(other), Some(own_ret)) => {
                ret(other, start, end).map(|r| own_ret - r)
            }
            _ => None,
        };
        let cells = vec![
            number(
                b,
                &format!("MKT-RET-{up}"),
                format!("{label} 수익률"),
                own_ret,
                Unit::Pct,
                "quote",
            ),
            number(
                b,
                &format!("MKT-RS-MARKET-{up}"),
                format!("{label} {} 대비 초과수익", s.market_index),
                vs(index),
                Unit::Pp,
                "sector",
            )
            .map_err(|c| {
                if index.is_none() {
                    cause(
                        "INDEX_BARS_MISSING",
                        format!("{} 일봉 없음", s.market_index),
                    )
                } else {
                    c
                }
            }),
            match &s.sector_index {
                Err(c) => Err(c.clone()),
                Ok(id) => number(
                    b,
                    &format!("MKT-RS-SECTOR-{up}"),
                    format!("{label} 업종지수({id}) 대비 초과수익"),
                    vs(sector),
                    Unit::Pp,
                    "sector",
                ),
            },
        ];
        rows.push(row(rid, label, cells));
    }
    b.ok("sector");
    b.table(table(
        "price_performance",
        "market",
        "주가 수익률",
        &["quote", "sector"],
        vec![
            ("absolute".into(), "주가".into()),
            ("vs_index".into(), format!("{} 대비", s.market_index)),
            ("vs_sector".into(), "업종 대비".into()),
        ],
        rows,
        Some("수정주가 보기 · 창 = 거래일 수(1주 5 · 1개월 21 · 3개월 63 · 6개월 126 · 1년 252), 연초 이후 = 지난해 마지막 종가부터".into()),
    ));
}

fn flows(b: &mut Builder, s: &Sources) {
    let unit = currency(s.market);
    let doc = match &s.doc {
        Ok(doc) => doc,
        Err(c) => {
            b.missing("flows", &c.code, c.detail.clone());
            return;
        }
    };
    let rows_of = doc_array(doc, &["investor_flow", "rows"]);
    if rows_of.is_empty() {
        b.missing("flows", "FLOWS_EMPTY", "저장 분석에 투자자별 매매가 없음");
        return;
    }
    let at = doc_at(s);
    let latest = rows_of
        .last()
        .map(|r| str_of(r, "date"))
        .unwrap_or_default();
    // The amounts' unit (`InvestorFlowSeries.value_unit`): KIS `_tr_pbmn` = 백만원 (the
    // contract's default), or won.
    let series = doc_path(doc, &["investor_flow"]);
    let (scale, unit_word) = match series.map(|f| str_of(f, "value_unit")) {
        Some("KRW") => (1.0, "원"),
        _ => (1_000_000.0, "KIS 백만원 × 1,000,000"),
    };
    // The fallback source states only foreign / institution / individual.
    let decomposed = series
        .and_then(|f| f.get("decomposed"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut rows = Vec::new();
    for (group, label) in [
        ("foreign", "외국인"),
        ("institution", "기관"),
        ("individual", "개인"),
        ("pension", "연기금"),
        ("investment_trust", "투신"),
    ] {
        let mut cells = Vec::new();
        if !decomposed && matches!(group, "pension" | "investment_trust") {
            for _ in 0..3 {
                cells.push(Err(cause(
                    "FLOWS_NOT_DECOMPOSED",
                    "기관 분해 없는 3분류 원천(외국인·기관·개인, FHKST01010900) — 연기금·투신 값 없음",
                )));
            }
            rows.push(row(group, label, cells));
            continue;
        }
        for n in [5usize, 20, 60] {
            let values: Vec<f64> = rows_of
                .iter()
                .rev()
                .take(n)
                .filter_map(|r| num_of(r, &format!("{group}_net_value")))
                .collect();
            cells.push(if values.len() < n {
                Err(cause(
                    "FLOWS_SHORT",
                    format!(
                        "최근 {n}거래일 중 {label} 순매수 금액이 있는 날 {}일 (행 {}개)",
                        values.len(),
                        rows_of.len().min(n)
                    ),
                ))
            } else {
                b.number(Num {
                    id: format!("FLOW-{}-D{n}", group.to_ascii_uppercase()),
                    input: "flows",
                    label: format!("{label} 최근 {n}거래일 순매수 금액 ({latest}까지)"),
                    value: values.iter().sum::<f64>() * scale,
                    unit,
                    decimals: 0,
                    grade: A,
                    source: format!("투자자별 매매 (저장 분석 investor_flow, {unit_word})"),
                    available_ns: at,
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", "순매수"))
            });
        }
        rows.push(row(group, label, cells));
    }
    b.ok("flows");
    b.table(table(
        "flows",
        "market",
        "투자자별 순매수",
        &["flows"],
        vec![
            ("d5".into(), "5거래일 순매수".into()),
            ("d20".into(), "20거래일 순매수".into()),
            ("d60".into(), "60거래일 순매수".into()),
        ],
        rows,
        None,
    ));
}

/// The foreign limit used (RPT-N7): KIS's current-price `hts_frgn_ehrt` as last observed
/// (`kr_status`), by its name the HTS foreign exhaustion rate.
fn foreign_limit_cell(b: &mut Builder, s: &Sources) -> Result<String, Cause> {
    let foreign = s.foreign.as_ref().map_err(Clone::clone)?;
    let value = foreign.exhaustion_pct.ok_or_else(|| {
        cause(
            "FOREIGN_FIELD_MISSING",
            format!(
                "외국인 한도 소진율 — {} 관측에 이 칸이 비어 있음",
                foreign.day
            ),
        )
    })?;
    b.number(Num {
        id: "MKT-FOREIGN-LIMIT".into(),
        input: "shorting",
        label: format!(
            "외국인 한도 소진율 ({} 관측 · KIS 현재가 hts_frgn_ehrt — 뜻은 칸 이름 기준, 실응답 대조 전)",
            foreign.day
        ),
        value,
        unit: Unit::Pct,
        decimals: 2,
        grade: Grade::B,
        source: "KIS 현재가 (features kr_status)".into(),
        available_ns: foreign.available_ns,
    })
    .ok_or_else(|| cause("NOT_COMPUTABLE", "외국인 한도 소진율"))
}

/// The last row of `doc`'s `path` array.
fn last<'a>(doc: &'a serde_json::Map<String, Value>, path: &[&str]) -> Option<&'a Value> {
    doc_array(doc, path).into_iter().last()
}

#[allow(clippy::too_many_lines)]
fn positioning(b: &mut Builder, s: &Sources) {
    let doc = match &s.doc {
        Ok(doc) => doc,
        Err(c) => {
            b.missing("shorting", &c.code, c.detail.clone());
            return;
        }
    };
    let at = doc_at(s);
    let interest = doc.get("short_interest").filter(|v| v.is_object());
    let interest_day = interest.map(|v| str_of(v, "data_date")).unwrap_or_default();
    let foreign_limit = foreign_limit_cell(b, s);
    let mut known = usize::from(foreign_limit.is_ok());
    let mut number = |b: &mut Builder,
                      id: &str,
                      label: String,
                      value: Option<f64>,
                      unit: Unit,
                      decimals: u32,
                      source: &str,
                      why: Cause|
     -> Result<String, Cause> {
        let out = value
            .and_then(|v| {
                b.number(Num {
                    id: id.into(),
                    input: "shorting",
                    label,
                    value: v,
                    unit,
                    decimals,
                    grade: A,
                    source: source.into(),
                    available_ns: at,
                })
            })
            .ok_or(why);
        known += usize::from(out.is_ok());
        out
    };
    let mut rows = Vec::new();
    if s.market == MarketId::Kr {
        let loan = last(doc, &["short_flow", "loan_rows"]);
        let credit = last(doc, &["credit_balance", "rows"]);
        rows.push(row(
            "foreign_limit_used",
            "외국인 한도 소진율",
            vec![foreign_limit],
        ));
        rows.push(row(
            "short_balance",
            "공매도 잔고",
            vec![number(
                b,
                "SHORT-BALANCE",
                format!("공매도 잔고 ({interest_day})"),
                interest.and_then(|v| num_of(v, "balance_qty")),
                Unit::Shares,
                0,
                "KRX 공매도 잔고 (저장 분석 short_interest)",
                cause("SHORT_INTEREST_MISSING", "공매도 잔고 없음"),
            )],
        ));
        rows.push(row(
            "short_balance_ratio",
            "공매도 잔고 비율",
            vec![number(
                b,
                "SHORT-BALANCE-RATIO",
                format!("공매도 잔고 비율 ({interest_day})"),
                interest.and_then(|v| num_of(v, "short_ratio_pct")),
                Unit::Pct,
                2,
                "KRX 공매도 잔고 (저장 분석 short_interest)",
                cause("SHORT_INTEREST_MISSING", "공매도 잔고 비율 없음"),
            )],
        ));
        rows.push(row(
            "loan_balance",
            "대차 잔고",
            vec![number(
                b,
                "SHORT-LOAN-BALANCE",
                format!(
                    "대차 잔고 ({})",
                    loan.map(|r| str_of(r, "date")).unwrap_or_default()
                ),
                loan.and_then(|r| num_of(r, "balance_qty")),
                Unit::Shares,
                0,
                "대차 잔고 (저장 분석 short_flow)",
                cause("LOAN_MISSING", "대차 잔고 없음"),
            )],
        ));
        rows.push(row(
            "credit_ratio",
            "신용 잔고율",
            vec![number(
                b,
                "MKT-CREDIT-RATIO",
                format!(
                    "신용 잔고율 ({})",
                    credit.map(|r| str_of(r, "date")).unwrap_or_default()
                ),
                credit.and_then(|r| num_of(r, "loan_balance_ratio_pct")),
                Unit::Pct,
                2,
                "KIS 신용잔고 (저장 분석 credit_balance)",
                cause("CREDIT_MISSING", "신용 잔고 없음"),
            )],
        ));
    } else {
        let balance = interest.and_then(|v| num_of(v, "balance_qty"));
        // Days to cover: the short interest over the 20 sessions' average volume.
        let adv = s.series.as_ref().ok().and_then(|series| {
            let own = series.get(&s.symbol)?;
            let from = own.volume.len().checked_sub(20)?;
            let mean = own.volume[from..].iter().sum::<f64>() / 20.0;
            (mean > 0.0).then_some(mean)
        });
        let sale = last(doc, &["short_flow", "sale_rows"]);
        rows.push(row(
            "short_interest",
            "공매도 잔고 (FINRA)",
            vec![number(
                b,
                "SHORT-INTEREST",
                format!("공매도 잔고 ({interest_day} 결제 기준)"),
                balance,
                Unit::Shares,
                0,
                "FINRA 공매도 잔고 (저장 분석 short_interest)",
                cause("SHORT_INTEREST_MISSING", "공매도 잔고 없음"),
            )],
        ));
        rows.push(row(
            "days_to_cover",
            "상환 일수",
            vec![number(
                b,
                "SHORT-DAYS-TO-COVER",
                "상환 일수 (공매도 잔고 / 20거래일 평균 거래량)".into(),
                balance.zip(adv).map(|(bal, adv)| bal / adv),
                Unit::Days,
                1,
                "코드 계산",
                cause(
                    "SHORT_INTEREST_MISSING",
                    "공매도 잔고 또는 20거래일 거래량 없음",
                ),
            )],
        ));
        rows.push(row(
            "short_volume_ratio",
            "공매도 거래 비중",
            vec![number(
                b,
                "SHORT-VOLUME-RATIO",
                format!(
                    "공매도 거래 비중 ({})",
                    sale.map(|r| str_of(r, "date")).unwrap_or_default()
                ),
                sale.and_then(|r| num_of(r, "short_volume_ratio_pct")),
                Unit::Pct,
                1,
                "FINRA 공매도 거래량 (저장 분석 short_flow)",
                cause("SHORT_VOLUME_MISSING", "공매도 거래 비중 없음"),
            )],
        ));
    }
    if known == 0 {
        b.missing(
            "shorting",
            "SHORTING_MISSING",
            "저장 분석에 공매도·대차·신용 자료가 없음",
        );
    } else {
        b.ok("shorting");
    }
    b.table(table(
        "positioning",
        "market",
        "공매도 · 대차 · 신용",
        &["shorting"],
        vec![("value".into(), "값".into())],
        rows,
        None,
    ));
}
