//! Section `shareholder` (주주환원·지배구조): dividends and buybacks by year, the major
//! holders, the insiders' trades (KR 임원·주요주주 소유 보고 / US Form 4) and, for US, the 13F
//! holders and the registered funds' (N-PORT) (layout `dividends`, `major_holders`,
//! `insider_trades`, `institutional_holders`, `fund_holders`).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use stock_analysis::ownership::{Kind as OwnershipKind, OwnershipRow};
use stock_analysis::report::contract::{Cause, Grade, Row, Unit};
use stock_analysis::staging::PeriodRow;
use stock_analysis::statements::{self, Basis, Line, Scope, StatementRow};
use stock_domain::market::MarketId;

use super::{
    Quote, amount, currency, doc_array, doc_at, doc_path, governance_none, num_of, price_decimals,
    str_of,
};
use crate::report::bundle::sources::{
    Sources, day_after_ns, filed_instant_ns, statements_cutoff_day,
};
use crate::report::bundle::{Builder, Num, cause, row, table};

const A: Grade = Grade::A;

pub(super) fn fill(b: &mut Builder, s: &Sources, periods: &[PeriodRow], quote: Option<&Quote>) {
    dividends(b, s, periods, quote);
    let Ok(doc) = &s.doc else {
        b.missing("ownership", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    b.ok("ownership");
    let kept: Vec<&OwnershipRow> = match &s.ownership {
        Ok(rows) => rows
            .iter()
            .filter(|row| row.available_at_ns <= s.as_of_ns)
            .collect(),
        Err(_) => Vec::new(),
    };
    major_holders(b, s, doc, &kept);
    insider_trades(b, s, doc, &kept);
    if s.market == MarketId::Us {
        institutional_holders(b, s, doc, quote);
        fund_holders(b, s);
    }
}

fn fund_columns() -> Vec<(String, String)> {
    [
        ("shares", "보유 주식 수"),
        ("stake", "지분율"),
        ("change_shares", "직전 보고 대비"),
        ("weight_in_fund", "펀드 내 비중"),
        ("value", "평가액"),
        ("status", "변화"),
        ("reported_for", "보고일"),
    ]
    .into_iter()
    .map(|(id, label)| (id.to_owned(), label.to_owned()))
    .collect()
}

/// A fund's change against its own previous report, in words.
fn fund_status(status: &str) -> &'static str {
    match status {
        "NEW" => "신규",
        "ADDED" => "증가",
        "CUT" => "감소",
        "UNCHANGED" => "유지",
        "FIRST_SEEN" => "첫 보고",
        _ => "이탈",
    }
}

/// The registered funds holding it (US, N-PORT: `stock_analysis::nport_models`): each fund's
/// latest report as of the bundle, its change against its own previous report, the stake in
/// the shares outstanding the analysis lake states (basis and date in the note).
fn fund_holders(b: &mut Builder, s: &Sources) {
    use stock_analysis::nport_models::{Measured, SharesOutstanding};

    let empty = |b: &mut Builder, blank: Cause| {
        let mut t = table(
            "fund_holders",
            "shareholder",
            "펀드 보유 (N-PORT)",
            &["nport"],
            fund_columns(),
            Vec::new(),
            None,
        );
        t.blank = Some(blank);
        b.table(t);
    };
    let holders = match &s.nport {
        Ok(holders) => holders,
        Err(why) => {
            b.missing("nport", &why.code, why.detail.clone());
            empty(b, why.clone());
            return;
        }
    };
    b.ok("nport");
    let current: Vec<_> = holders
        .funds
        .iter()
        .filter_map(|fund| fund.current.as_ref().map(|now| (fund, now)))
        .collect();
    if current.is_empty() {
        empty(
            b,
            cause(
                "NPORT_NO_HOLDERS",
                format!(
                    "공개된 N-PORT 보고(등록 펀드·ETF)에 이 종목 보유 없음 — {}",
                    holders.lag
                ),
            ),
        );
        return;
    }
    let unit = currency(s.market);
    let mut rows = Vec::new();
    for (fund, now) in current {
        let key = fund
            .holder_key
            .to_ascii_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let name = fund.holder_name.as_deref().unwrap_or(&fund.holder_key);
        let source = format!("SEC N-PORT {} (접수 {})", now.report_date, now.accession);
        let id = |col: &str| {
            format!(
                "OWN-NPORT-{}-{}",
                key.to_ascii_uppercase(),
                col.to_ascii_uppercase()
            )
        };
        let number = |b: &mut Builder,
                      col: &str,
                      label: &str,
                      value: Option<f64>,
                      unit: Unit,
                      d: u32,
                      why: Cause| {
            value
                .and_then(|v| {
                    b.number(Num {
                        id: id(col),
                        input: "nport",
                        label: format!("N-PORT {name} {label} ({})", now.report_date),
                        value: v,
                        unit,
                        decimals: d,
                        grade: A,
                        source: source.clone(),
                        available_ns: now.available_at_ns,
                    })
                })
                .ok_or(why)
        };
        let ratio = |measured: &Measured<f64>| match measured {
            Measured::Known { value } => Some(value * 100.0),
            Measured::Missing(_) => None,
        };
        let why_of = |measured: &Measured<f64>, fallback: &str| match measured {
            Measured::Missing(missing) => cause(missing.missing, missing.detail.clone()),
            Measured::Known { .. } => cause("NOT_STATED", fallback.to_owned()),
        };
        let cells = vec![
            number(
                b,
                "shares",
                "보유 주식 수",
                now.shares.as_f64(),
                Unit::Shares,
                0,
                cause("SHARES_UNKNOWN", "주식 수(NS) 보유 행 없음"),
            ),
            number(
                b,
                "stake",
                "지분율 (보유 / 발행주식수)",
                ratio(&fund.pct_of_outstanding),
                Unit::Pct,
                3,
                why_of(&fund.pct_of_outstanding, "지분율 없음"),
            ),
            match &fund.shares_change {
                Some(change) => number(
                    b,
                    "change_shares",
                    "직전 보고 대비 주식 수",
                    change.as_f64(),
                    Unit::Shares,
                    0,
                    cause("SHARES_UNKNOWN", "주식 수(NS) 보유 행 없음"),
                ),
                None => Err(cause(
                    "FIRST_SEEN",
                    "lake 에 이 펀드의 직전 보고가 없음 (첫 보고)",
                )),
            },
            number(
                b,
                "weight_in_fund",
                "펀드 내 비중 (평가액 / 순자산)",
                ratio(&fund.weight_in_fund),
                Unit::Pct,
                2,
                why_of(&fund.weight_in_fund, "펀드 내 비중 없음"),
            ),
            number(
                b,
                "value",
                "평가액",
                now.value_usd.as_f64(),
                unit,
                0,
                cause("VALUE_UNKNOWN", "평가액 없음"),
            ),
            b.text(
                id("status"),
                "nport",
                format!("N-PORT {name} 직전 보고 대비"),
                fund_status(fund.status),
                Unit::Text,
                A,
                source.clone(),
                None,
                now.available_at_ns,
            )
            .ok_or_else(|| cause("NOT_STATED", "변화 없음")),
            b.text(
                id("reported_for"),
                "nport",
                format!("N-PORT {name} 보고일"),
                &now.report_date,
                Unit::Date,
                A,
                source.clone(),
                None,
                now.available_at_ns,
            )
            .ok_or_else(|| cause("NOT_STATED", "보고일 없음")),
        ];
        rows.push(row(&key, name, cells));
    }
    let basis = match &holders.shares_outstanding {
        SharesOutstanding::Known(fact) => {
            format!("발행주식수 {} {} 기준", fact.basis, fact.as_of)
        }
        SharesOutstanding::Missing(missing) => format!("발행주식수 없음 ({})", missing.missing),
    };
    b.table(table(
        "fund_holders",
        "shareholder",
        "펀드 보유 (N-PORT)",
        &["nport"],
        fund_columns(),
        rows,
        Some(format!(
            "N-PORT 등록 펀드·ETF 보유 상위 {} / 전체 {} 펀드 · {basis} · {}",
            holders.funds.iter().filter(|f| f.current.is_some()).count(),
            holders.summary.holders,
            holders.lag
        )),
    ));
}

/// The listed shares known on `day` (the PIT share history), else the current count.
fn shares_on(s: &Sources, day: NaiveDate, quote: Option<&Quote>) -> Option<f64> {
    s.shares
        .as_ref()
        .ok()
        .and_then(|list| list.iter().rev().find(|(known, _)| *known <= day))
        .map(|(_, shares)| *shares)
        .or_else(|| quote.and_then(|q| q.shares))
}

/// The last raw close of `year` (the session the year closed on).
fn year_end_close(s: &Sources, year: i32) -> Option<f64> {
    s.raw_close
        .range(..NaiveDate::from_ymd_opt(year + 1, 1, 1)?)
        .next_back()
        .filter(|(day, _)| day.year() == year)
        .map(|(_, close)| *close)
}

#[allow(clippy::too_many_lines)]
fn dividends(b: &mut Builder, s: &Sources, periods: &[PeriodRow], quote: Option<&Quote>) {
    let unit = currency(s.market);
    let dividends = match &s.dividends {
        Ok(d) if !d.events.is_empty() => d,
        Ok(d) => {
            match d.left_out_text() {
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
            }
            return;
        }
        Err(c) => {
            b.missing("dividends", &c.code, c.detail.clone());
            return;
        }
    };
    let mut per_year: BTreeMap<i32, f64> = BTreeMap::new();
    for event in &dividends.events {
        *per_year.entry(event.date.year()).or_default() += event.cash;
    }
    let years: Vec<i32> = per_year.keys().rev().take(5).rev().copied().collect();
    let buybacks = Buybacks::of(s);
    // The common shares retired per fiscal year (KR, statements.v1 — the annual business report's
    // treasury table), as known at the bundle's instant.
    let retired: BTreeMap<i32, &StatementRow> = match &s.statements {
        Ok(rows) => statements::as_of(rows, statements_cutoff_day(s.as_of_ns))
            .into_iter()
            .filter(|row| {
                row.line == Line::TreasuryRetiredCommon
                    && row.basis == Basis::FiledAnnual
                    && row.scope == Scope::Issuer
            })
            .map(|row| (row.fiscal_year, row))
            .collect(),
        Err(_) => BTreeMap::new(),
    };
    let mut rows: Vec<Vec<Result<String, Cause>>> = vec![Vec::new(); 7];
    for year in &years {
        let dps = per_year[year];
        let year_end = NaiveDate::from_ymd_opt(*year, 12, 31);
        let shares = year_end.and_then(|d| shares_on(s, d, quote));
        let close = year_end_close(s, *year);
        let total = shares.map(|sh| dps * sh);
        let net_income = periods
            .iter()
            .find(|p| p.period_type == "ANNUAL" && p.fiscal_year == *year)
            .and_then(|p| amount(p, "net_income"));
        let buyback = buybacks.in_year(*year);
        let number = |b: &mut Builder,
                      id: &str,
                      label: String,
                      value: Option<f64>,
                      unit: Unit,
                      decimals: u32,
                      input: &str,
                      source: &str,
                      why: Cause| {
            value
                .and_then(|v| {
                    b.number(Num {
                        id: format!("DIV-{year}-{id}"),
                        input,
                        label,
                        value: v,
                        unit,
                        decimals,
                        grade: A,
                        source: source.into(),
                        available_ns: s.as_of_ns,
                    })
                })
                .ok_or(why)
        };
        let basis = dividends.basis.label();
        rows[0].push(number(
            b,
            "DPS",
            format!("{year} 주당 현금배당 ({basis} 연도 합)"),
            Some(dps),
            unit,
            price_decimals(s.market),
            "dividends",
            "corporate_actions DIVIDEND",
            cause("NOT_COMPUTABLE", "배당"),
        ));
        rows[1].push(number(
            b,
            "PAYOUT",
            format!("{year} 배당성향 (배당 총액 / 순이익)"),
            match (total, net_income) {
                (Some(t), Some(ni)) if ni > 0.0 => Some(t / ni * 100.0),
                _ => None,
            },
            Unit::Pct,
            1,
            "dividends",
            "코드 계산 (그해 말 상장주식수)",
            cause(
                "PAYOUT_NOT_COMPUTABLE",
                "그해 순이익(양수) 또는 주식수 없음",
            ),
        ));
        rows[2].push(number(
            b,
            "YIELD",
            format!("{year} 배당수익률 (DPS / 그해 마지막 종가)"),
            match close {
                Some(c) if c > 0.0 => Some(dps / c * 100.0),
                _ => None,
            },
            Unit::Pct,
            1,
            "dividends",
            "코드 계산 (원주가)",
            cause("YEAR_END_CLOSE_MISSING", "그해 마지막 종가 없음"),
        ));
        rows[3].push(number(
            b,
            "TOTAL",
            format!("{year} 배당 총액 (DPS × 그해 말 상장주식수)"),
            total,
            unit,
            0,
            "dividends",
            "코드 계산",
            cause("SHARES_HISTORY_MISSING", "그해 말 상장주식수 없음"),
        ));
        rows[4].push(match &buyback {
            Ok((v, label, source)) => number(
                b,
                "BUYBACK",
                label.clone(),
                Some(*v),
                unit,
                0,
                "ownership",
                source,
                cause("NOT_COMPUTABLE", "자기주식 취득"),
            ),
            Err(c) => Err(c.clone()),
        });
        let buyback = buyback.map(|(v, _, _)| v);
        // The shares retired, valued at the year's last close — the table's own rule for a
        // year's amount (the dividends' total is DPS × the year-end shares); not the price the
        // shares were retired at.
        rows[5].push(match s.market {
            MarketId::Us => Err(cause(
                "TREASURY_CANCELLATION_NOT_READ",
                "미장 자기주식 소각액은 아직 읽지 않음 — SEC companyfacts 의 소각 항목을 연결하지 않음",
            )),
            MarketId::Kr => match (retired.get(year), close) {
                (Some(row), Some(c)) if c > 0.0 => b
                    .number(Num {
                        id: format!("DIV-{year}-BUYBACK_CANCELLED"),
                        input: "ownership",
                        label: format!(
                            "{year} 자기주식 소각 {:.0}주 × 그해 마지막 종가",
                            row.value
                        ),
                        value: row.value * c,
                        unit,
                        decimals: 0,
                        grade: A,
                        source: "사업보고서 자기주식 취득 및 처분 현황 소각 수량 (statements.v1) × 원주가 종가 — 코드 계산"
                            .into(),
                        available_ns: day_after_ns(row.available_date),
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", "자기주식 소각")),
                (Some(_), _) => Err(cause(
                    "YEAR_END_CLOSE_MISSING",
                    "그해 마지막 종가 없음 — 소각 수량은 있음",
                )),
                (None, _) => Err(match &s.statements {
                    Err(c) => c.clone(),
                    Ok(_) => cause(
                        "NOT_STATED",
                        format!(
                            "{year} 사업보고서에 보통주 소각 수량이 없음 (자기주식 취득 및 처분 현황)"
                        ),
                    ),
                }),
            },
        });
        let market_cap = shares.zip(close).map(|(sh, c)| sh * c);
        rows[6].push(number(
            b,
            "SHAREHOLDER_YIELD",
            format!("{year} 주주환원 수익률 ((배당 총액 + 자기주식 취득) / 그해 말 시가총액)"),
            match (total, &buyback, market_cap) {
                (Some(t), Ok(bb), Some(cap)) if cap > 0.0 => Some((t + bb) / cap * 100.0),
                _ => None,
            },
            Unit::Pct,
            1,
            "dividends",
            "코드 계산",
            buyback
                .clone()
                .err()
                .unwrap_or_else(|| cause("NOT_COMPUTABLE", "배당 총액 또는 그해 말 시가총액 없음")),
        ));
    }
    b.ok("dividends");
    let labels = [
        ("dps", "주당 배당"),
        ("payout", "배당성향"),
        ("dividend_yield", "배당수익률"),
        ("dividends_total", "배당 총액"),
        ("buyback_amount", "자기주식 취득"),
        ("buyback_cancelled", "자기주식 소각"),
        ("shareholder_yield", "주주환원 수익률"),
    ];
    let table_rows = labels
        .iter()
        .zip(rows)
        .map(|((rid, label), cells)| row(rid, label, cells))
        .collect();
    // The cover's yield: the latest year's DPS over the price now (a fact of its own — the
    // table's yields are over each year's last close).
    if let (Some(year), Some(q)) = (years.last(), quote)
        && q.price > 0.0
    {
        b.number(Num {
            id: "DIV-YIELD-NOW".into(),
            input: "dividends",
            label: format!("배당수익률 ({year} 주당 배당 / 현재가)"),
            value: per_year[year] / q.price * 100.0,
            unit: Unit::Pct,
            decimals: 1,
            grade: A,
            source: "코드 계산".into(),
            available_ns: s.as_of_ns,
        });
    }
    b.table(table(
        "dividends",
        "shareholder",
        "배당 · 자기주식",
        &["dividends", "ownership"],
        years
            .iter()
            .map(|y| (format!("{y}A"), format!("{y}A")))
            .collect(),
        table_rows,
        Some({
            let mut note = format!(
                "{} 기준 연도 합 · 배당 총액·성향은 그해 말 상장주식수 · {}",
                dividends.basis.label(),
                buybacks.basis()
            );
            if let Some(left_out) = dividends.left_out_text() {
                note.push_str(&format!(" · 합에서 빠진 배당: {left_out}"));
            }
            note
        }),
    ));
}

/// The buybacks per year — two different facts, each labelled as what it is: KR the treasury-stock
/// acquisitions decided (DART 자기주식취득결정, the amount decided — not executed), US the
/// repurchases made (SEC companyfacts, the fiscal year's aggregate).
struct Buybacks<'a> {
    market: MarketId,
    governance: Result<&'a Value, Cause>,
}

impl<'a> Buybacks<'a> {
    fn of(s: &'a Sources) -> Buybacks<'a> {
        let governance = match &s.doc {
            Ok(doc) => doc
                .get("governance")
                .filter(|g| g.is_object())
                .ok_or_else(|| {
                    cause(
                        "GOVERNANCE_MISSING",
                        "저장 분석에 지배구조·자본거래 항목이 없음",
                    )
                }),
            Err(c) => Err(c.clone()),
        };
        Buybacks {
            market: s.market,
            governance,
        }
    }

    /// The table note's words for the basis.
    fn basis(&self) -> &'static str {
        match self.market {
            MarketId::Kr => "자기주식 = 취득 결정 금액(DART 결정 공시, 집행 아님)",
            MarketId::Us => "자기주식 = 매입 실적(SEC 연간 집계, 회계연도 말이 그해인 기간)",
        }
    }

    /// `year`'s buyback: (amount, its label, its source), or why none.
    fn in_year(&self, year: i32) -> Result<(f64, String, String), Cause> {
        let governance = self.governance.clone()?;
        match self.market {
            MarketId::Kr => {
                // A year before the window has no decisions read (not none decided).
                let from: Option<i32> = governance
                    .get("window_start")
                    .and_then(Value::as_str)
                    .and_then(|d| d.get(..4))
                    .and_then(|y| y.parse().ok());
                match from {
                    Some(from) if year >= from => {
                        let decided: f64 = governance
                            .get("treasury_events")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter(|e| str_of(e, "kind") == "ACQUISITION")
                            .filter(|e| {
                                let day = match str_of(e, "decided_date") {
                                    "" => str_of(e, "filed_date"),
                                    day => day,
                                };
                                day.get(..4).and_then(|y| y.parse::<i32>().ok()) == Some(year)
                            })
                            .filter_map(|e| num_of(e, "amount_krw"))
                            .sum();
                        Ok((
                            decided,
                            format!("{year} 자기주식 취득 결정 금액 (결정 공시 합 — 집행 아님)"),
                            "DART 자기주식취득결정 (저장 분석 governance)".to_owned(),
                        ))
                    }
                    Some(from) => Err(cause(
                        "OUTSIDE_FILING_WINDOW",
                        format!("자기주식 결정은 {from}년부터 읽음"),
                    )),
                    None => Err(cause(
                        "GOVERNANCE_WINDOW_MISSING",
                        "지배구조 조회창이 없어 '결정 없음'과 '읽지 않음'을 가를 수 없음",
                    )),
                }
            }
            MarketId::Us => {
                let date = |v: &Value, key: &str| {
                    NaiveDate::parse_from_str(str_of(v, key), "%Y-%m-%d").ok()
                };
                // The fiscal year's aggregate: a period of a year ending in `year`; a refiled
                // period counts once, its latest filing.
                let annual = governance
                    .get("repurchase_periods")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|r| {
                        let (start, end) = (date(r, "period_start")?, date(r, "period_end")?);
                        let days = (end - start).num_days();
                        (end.year() == year && (350..=380).contains(&days))
                            .then_some((r, start, end))
                    })
                    .max_by(|x, y| str_of(x.0, "filed_date").cmp(str_of(y.0, "filed_date")));
                let Some((r, start, end)) = annual else {
                    return Err(cause(
                        "REPURCHASE_YEAR_NOT_FILED",
                        format!(
                            "{year} 에 끝나는 회계연도의 매입 연간 집계가 저장 분석의 매입 기간 목록에 없음"
                        ),
                    ));
                };
                let amount = num_of(r, "amount").ok_or_else(|| {
                    cause(
                        "REPURCHASE_AMOUNT_NOT_FILED",
                        format!("{start} ~ {end} 매입은 주식 수만 보고(금액 없음)"),
                    )
                })?;
                Ok((
                    amount,
                    format!("{year} 자기주식 매입 실적 ({start} ~ {end} 회계연도)"),
                    format!(
                        "SEC companyfacts {} {}",
                        str_of(r, "amount_tag"),
                        str_of(r, "accession_number")
                    ),
                ))
            }
        }
    }
}

/// Why a table the stored analysis fills is blank: the ownership ledger's cause first (the
/// instrument is not in the fetchers' scope yet — when it will be), else the stored analysis's.
fn blank_cause(s: &Sources, doc: &serde_json::Map<String, Value>, axis: &str, what: &str) -> Cause {
    match &s.ownership {
        Err(c) if c.code != "NOT_REQUESTED" => cause(&c.code, format!("{what} — {}", c.detail)),
        _ => governance_none(doc, axis, what),
    }
}

/// KR major holders from `ownership.v1` (RPT-N5): the latest periodic report's largest
/// shareholder and related parties (`LARGEST`, as of its 결산기준일), then each 5 % holder's
/// latest report (`MAJOR_HOLDER`) the periodic report does not name; the largest stake first.
fn kept_major_holders(b: &mut Builder, kept: &[&OwnershipRow]) -> Vec<Row> {
    let report = kept
        .iter()
        .filter(|row| row.kind == OwnershipKind::Largest)
        .map(|row| (row.filed_on, row.receipt_no.as_str()))
        .max();
    let mut holders: Vec<&OwnershipRow> = report
        .map(|(_, receipt)| {
            kept.iter()
                .copied()
                .filter(|row| row.kind == OwnershipKind::Largest && row.receipt_no == receipt)
                .collect()
        })
        .unwrap_or_default();
    let named: BTreeSet<&str> = holders
        .iter()
        .copied()
        .map(|row| row.reporter.as_str())
        .collect();
    let mut latest: BTreeMap<&str, &OwnershipRow> = BTreeMap::new();
    for row in kept
        .iter()
        .copied()
        .filter(|row| row.kind == OwnershipKind::MajorHolder)
    {
        if latest
            .get(row.reporter.as_str())
            .is_none_or(|held| (row.filed_on, &row.receipt_no) > (held.filed_on, &held.receipt_no))
        {
            latest.insert(&row.reporter, row);
        }
    }
    holders.extend(
        latest
            .into_values()
            .filter(|row| !named.contains(row.reporter.as_str())),
    );
    holders.sort_by(|x, y| {
        y.holding_pct
            .unwrap_or(0.0)
            .total_cmp(&x.holding_pct.unwrap_or(0.0))
    });
    let mut rows = Vec::new();
    for (i, holder) in holders.iter().take(15).enumerate() {
        // The periodic report's total line is the group's sum, not a holder: said so.
        let total = holder.kind == OwnershipKind::Largest
            && matches!(holder.reporter.trim(), "계" | "합계" | "총계");
        let name = if total {
            "최대주주·특수관계인 합계".to_owned()
        } else {
            holder.reporter.clone()
        };
        let label = match holder.security.as_deref() {
            Some(kind) if kind != "보통주" => format!("{name} ({kind})"),
            _ => name,
        };
        let source = match holder.kind {
            OwnershipKind::Largest => format!(
                "{} 최대주주 현황 {}",
                holder.report_type.as_deref().unwrap_or("정기보고서"),
                holder.receipt_no
            ),
            _ => format!("대량보유 상황 보고 {}", holder.receipt_no),
        };
        let when = holder.available_at_ns;
        let relation = match holder.kind {
            OwnershipKind::Largest if total => "합계".to_owned(),
            OwnershipKind::Largest => holder
                .role
                .clone()
                .unwrap_or_else(|| "최대주주 현황".to_owned()),
            _ => match holder.report_type.as_deref() {
                Some(kind) => format!("대량보유 보고 ({kind})"),
                None => "대량보유 보고".to_owned(),
            },
        };
        let as_of = stock_analysis::time::date_label(holder.event_date.unwrap_or(holder.filed_on));
        let text = |b: &mut Builder, col: &str, what: &str, value: &str, unit: Unit| {
            b.text(
                format!("OWN-HOLDER-{i}-{}", col.to_ascii_uppercase()),
                "ownership",
                format!("{label} {what}"),
                value,
                unit,
                A,
                source.clone(),
                None,
                when,
            )
            .ok_or_else(|| cause("NOT_STATED", format!("{what} 없음")))
        };
        let number =
            |b: &mut Builder, col: &str, what: &str, value: Option<f64>, unit: Unit, d: u32| {
                value
                    .and_then(|v| {
                        b.number(Num {
                            id: format!("OWN-HOLDER-{i}-{}", col.to_ascii_uppercase()),
                            input: "ownership",
                            label: format!("{label} {what}"),
                            value: v,
                            unit,
                            decimals: d,
                            grade: A,
                            source: source.clone(),
                            available_ns: when,
                        })
                    })
                    .ok_or_else(|| cause("NOT_STATED", format!("{what} 없음")))
            };
        let cells = vec![
            text(b, "relation", "관계", &relation, Unit::Text),
            number(
                b,
                "shares",
                "보유 주식 수",
                holder.shares_after,
                Unit::Shares,
                0,
            ),
            number(b, "stake", "지분율", holder.holding_pct, Unit::Pct, 2),
            number(
                b,
                "change",
                match holder.kind {
                    OwnershipKind::Largest => "기초 대비",
                    _ => "직전 보고 대비",
                },
                holder.holding_pct_change,
                Unit::Pp,
                2,
            ),
            text(b, "as_of", "기준일", &as_of, Unit::Date),
        ];
        rows.push(row(&format!("holder-{i}"), &label, cells));
    }
    rows
}

fn major_holders(
    b: &mut Builder,
    s: &Sources,
    doc: &serde_json::Map<String, Value>,
    kept: &[&OwnershipRow],
) {
    if s.market == MarketId::Kr
        && kept.iter().any(|row| {
            matches!(
                row.kind,
                OwnershipKind::Largest | OwnershipKind::MajorHolder
            )
        })
    {
        let rows = kept_major_holders(b, kept);
        b.table(table(
            "major_holders",
            "shareholder",
            "주요 주주 (최대주주 · 특수관계인 · 5% 이상)",
            &["ownership"],
            vec![
                ("relation".into(), "관계".into()),
                ("shares".into(), "주식 수".into()),
                ("stake".into(), "지분율".into()),
                ("change".into(), "직전 보고 대비".into()),
                ("as_of".into(), "기준일".into()),
            ],
            rows,
            Some(
                "최근 정기보고서의 최대주주·특수관계인 (결산기준일) + 보유자마다 가장 최근 대량보유 보고 (ownership.v1)"
                    .into(),
            ),
        ));
        return;
    }
    let at = doc_at(s);
    // The latest filing of each holder.
    let mut latest: BTreeMap<String, &Value> = BTreeMap::new();
    for item in doc_array(doc, &["governance", "major_holders"]) {
        let holder = str_of(item, "reporter").trim().to_owned();
        if holder.is_empty() {
            continue;
        }
        if latest
            .get(&holder)
            .is_none_or(|held| str_of(item, "filed_date") > str_of(held, "filed_date"))
        {
            latest.insert(holder, item);
        }
    }
    let mut holders: Vec<(String, &Value)> = latest.into_iter().collect();
    holders.sort_by(|x, y| {
        num_of(y.1, "holding_pct")
            .unwrap_or(0.0)
            .total_cmp(&num_of(x.1, "holding_pct").unwrap_or(0.0))
    });
    let mut rows = Vec::new();
    for (i, (holder, item)) in holders.iter().take(15).enumerate() {
        let when = filed_instant_ns(str_of(item, "filed_date"))
            .unwrap_or(at)
            .min(at);
        let source = format!(
            "{} {}",
            str_of(item, "report_type"),
            str_of(item, "receipt_no")
        );
        let text = |b: &mut Builder, col: &str, label: &str, value: &str, unit: Unit| {
            b.text(
                format!("OWN-HOLDER-{i}-{}", col.to_ascii_uppercase()),
                "ownership",
                format!("{holder} {label}"),
                value,
                unit,
                A,
                source.clone(),
                None,
                when,
            )
            .ok_or_else(|| cause("NOT_STATED", format!("{label} 없음")))
        };
        let number =
            |b: &mut Builder, col: &str, label: &str, value: Option<f64>, unit: Unit, d: u32| {
                value
                    .and_then(|v| {
                        b.number(Num {
                            id: format!("OWN-HOLDER-{i}-{}", col.to_ascii_uppercase()),
                            input: "ownership",
                            label: format!("{holder} {label}"),
                            value: v,
                            unit,
                            decimals: d,
                            grade: A,
                            source: source.clone(),
                            available_ns: when,
                        })
                    })
                    .ok_or_else(|| cause("NOT_STATED", format!("{label} 없음")))
            };
        let relation = str_of(item, "report_type");
        let as_of = {
            let event = str_of(item, "event_date");
            if event.is_empty() {
                str_of(item, "filed_date")
            } else {
                event
            }
        };
        let cells = vec![
            text(b, "relation", "보고 유형", relation, Unit::Text),
            number(
                b,
                "shares",
                "보유 주식 수",
                num_of(item, "shares"),
                Unit::Shares,
                0,
            ),
            number(
                b,
                "stake",
                "지분율",
                num_of(item, "holding_pct"),
                Unit::Pct,
                2,
            ),
            number(
                b,
                "change",
                "직전 보고 대비",
                num_of(item, "holding_pct_change"),
                Unit::Pp,
                2,
            ),
            text(b, "as_of", "기준일", as_of, Unit::Date),
        ];
        rows.push(row(holder, holder, cells));
    }
    let mut t = table(
        "major_holders",
        "shareholder",
        "주요 주주 (최대주주 · 특수관계인 · 5% 이상)",
        &["ownership"],
        vec![
            ("relation".into(), "관계".into()),
            ("shares".into(), "주식 수".into()),
            ("stake".into(), "지분율".into()),
            ("change".into(), "직전 보고 대비".into()),
            ("as_of".into(), "기준일".into()),
        ],
        rows,
        Some("보유자마다 가장 최근 보고 (KR 대량보유 상황 보고 / US 13D·13G)".into()),
    );
    if t.rows.is_empty() {
        t.blank = Some(match s.market {
            MarketId::Kr => blank_cause(s, doc, "major_holders", "대량보유 보고"),
            MarketId::Us => governance_none(doc, "major_holders", "대량보유 보고"),
        });
    }
    b.table(t);
}

/// The insiders' trades from `ownership.v1` (RPT-N5): the latest 20 filing lines, newest
/// filing first — a KR insider's holding report or a US Form 4 transaction each.
fn kept_insider_trades(b: &mut Builder, s: &Sources, kept: &[&OwnershipRow]) -> Vec<Row> {
    let unit = currency(s.market);
    let mut lines: Vec<&OwnershipRow> = kept
        .iter()
        .copied()
        .filter(|row| row.kind == OwnershipKind::Insider)
        .collect();
    lines.sort_by(|x, y| {
        (y.filed_on, &y.receipt_no, std::cmp::Reverse(y.line_no)).cmp(&(
            x.filed_on,
            &x.receipt_no,
            std::cmp::Reverse(x.line_no),
        ))
    });
    let mut rows = Vec::new();
    for line in lines.into_iter().take(20) {
        let receipt = &line.receipt_no;
        let when = line.available_at_ns;
        let person = line.reporter.as_str();
        let source = match line.source_id.as_str() {
            "sec_form4" => format!(
                "SEC Form {} {receipt}",
                line.report_type.as_deref().unwrap_or("4")
            ),
            _ => format!("임원·주요주주 소유 보고 {receipt}"),
        };
        let id = |col: &str| {
            format!(
                "OWN-INSIDER-{receipt}-{}-{}",
                line.line_no,
                col.to_ascii_uppercase()
            )
        };
        let traded = stock_analysis::time::date_label(line.event_date.unwrap_or(line.filed_on));
        let text = |b: &mut Builder, col: &str, label: &str, value: Option<&str>, unit: Unit| {
            value
                .and_then(|value| {
                    b.text(
                        id(col),
                        "ownership",
                        format!("{person} {label}"),
                        value,
                        unit,
                        A,
                        source.clone(),
                        None,
                        when,
                    )
                })
                .ok_or_else(|| cause("NOT_STATED", format!("{label} 없음")))
        };
        let number = |b: &mut Builder,
                      col: &str,
                      label: &str,
                      value: Option<f64>,
                      unit: Unit,
                      d: u32,
                      why: Cause| {
            value
                .and_then(|v| {
                    b.number(Num {
                        id: id(col),
                        input: "ownership",
                        label: format!("{person} {label}"),
                        value: v,
                        unit,
                        decimals: d,
                        grade: A,
                        source: source.clone(),
                        available_ns: when,
                    })
                })
                .ok_or(why)
        };
        let no_price = || {
            cause(
                "NOT_STATED",
                match s.market {
                    MarketId::Kr => {
                        "보고에 거래 단가 없음 (KR 임원·주요주주 소유 보고는 변동 수량만)"
                    }
                    MarketId::Us => "이 거래에 단가가 적혀 있지 않음 (부여·증여 등)",
                },
            )
        };
        let change = line.shares_change;
        let transaction = transaction_word(line.transaction_code.as_deref().unwrap_or(""), change);
        let cells = vec![
            text(b, "traded_on", "거래일", Some(traded.as_str()), Unit::Date),
            text(b, "person", "보고자", Some(person), Unit::Text),
            text(b, "role", "지위", line.role.as_deref(), Unit::Text),
            text(
                b,
                "transaction",
                "거래",
                Some(transaction.as_str()),
                Unit::Text,
            ),
            number(
                b,
                "shares",
                "주식 수",
                change.map(f64::abs),
                Unit::Shares,
                0,
                cause("NOT_STATED", "변동 수량 없음"),
            ),
            number(
                b,
                "price",
                "단가",
                line.price,
                unit,
                price_decimals(s.market),
                no_price(),
            ),
            number(
                b,
                "value",
                "금액",
                change.zip(line.price).map(|(c, p)| c.abs() * p),
                unit,
                0,
                no_price(),
            ),
            number(
                b,
                "holding_after",
                "거래 후 보유",
                line.shares_after,
                Unit::Shares,
                0,
                cause("NOT_STATED", "거래 후 보유 없음"),
            ),
        ];
        rows.push(row(&format!("{receipt}-{}", line.line_no), person, cells));
    }
    rows
}

/// Form 4 transaction codes in words.
fn transaction_word(code: &str, change: Option<f64>) -> String {
    match code {
        "P" => "장내 매수".into(),
        "S" => "장내 매도".into(),
        "A" => "부여".into(),
        "M" => "옵션 행사".into(),
        "F" => "세금 납부용 처분".into(),
        "G" => "증여".into(),
        "" => match change {
            Some(c) if c > 0.0 => "증가".into(),
            Some(c) if c < 0.0 => "감소".into(),
            _ => "변동 없음".into(),
        },
        other => format!("코드 {other}"),
    }
}

fn insider_trades(
    b: &mut Builder,
    s: &Sources,
    doc: &serde_json::Map<String, Value>,
    kept: &[&OwnershipRow],
) {
    let unit = currency(s.market);
    let at = doc_at(s);
    let kept_rows = kept
        .iter()
        .any(|row| row.kind == OwnershipKind::Insider)
        .then(|| kept_insider_trades(b, s, kept));
    let mut items = if kept_rows.is_some() {
        Vec::new()
    } else {
        doc_array(doc, &["governance", "insider_trades"])
    };
    items.sort_by(|x, y| str_of(y, "filed_date").cmp(str_of(x, "filed_date")));
    let mut rows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for item in items {
        let receipt = str_of(item, "receipt_no");
        if receipt.is_empty() || !seen.insert(receipt.to_owned()) {
            continue;
        }
        if rows.len() == 20 {
            break;
        }
        let when = filed_instant_ns(str_of(item, "filed_date"))
            .unwrap_or(at)
            .min(at);
        let person = str_of(item, "reporter");
        let source = format!("소유 보고 {receipt}");
        let id = |col: &str| format!("OWN-INSIDER-{receipt}-{}", col.to_ascii_uppercase());
        let traded = {
            let day = str_of(item, "transaction_date");
            if day.is_empty() {
                str_of(item, "filed_date")
            } else {
                day
            }
        };
        let change = num_of(item, "shares_change");
        let price = num_of(item, "transaction_price");
        let text = |b: &mut Builder, col: &str, label: &str, value: &str, unit: Unit| {
            b.text(
                id(col),
                "ownership",
                format!("{person} {label}"),
                value,
                unit,
                A,
                source.clone(),
                None,
                when,
            )
            .ok_or_else(|| cause("NOT_STATED", format!("{label} 없음")))
        };
        let number = |b: &mut Builder,
                      col: &str,
                      label: &str,
                      value: Option<f64>,
                      unit: Unit,
                      d: u32,
                      why: Cause| {
            value
                .and_then(|v| {
                    b.number(Num {
                        id: id(col),
                        input: "ownership",
                        label: format!("{person} {label}"),
                        value: v,
                        unit,
                        decimals: d,
                        grade: A,
                        source: source.clone(),
                        available_ns: when,
                    })
                })
                .ok_or(why)
        };
        let no_price = || {
            cause(
                "NOT_STATED",
                "보고에 거래 단가 없음 (KR 임원·주요주주 소유 보고는 변동 수량만)",
            )
        };
        let cells = vec![
            text(b, "traded_on", "거래일", traded, Unit::Date),
            text(b, "person", "보고자", person, Unit::Text),
            text(b, "role", "지위", str_of(item, "officer_role"), Unit::Text),
            text(
                b,
                "transaction",
                "거래",
                &transaction_word(str_of(item, "transaction_code"), change),
                Unit::Text,
            ),
            number(
                b,
                "shares",
                "주식 수",
                change.map(f64::abs),
                Unit::Shares,
                0,
                cause("NOT_STATED", "변동 수량 없음"),
            ),
            number(
                b,
                "price",
                "단가",
                price,
                unit,
                price_decimals(s.market),
                no_price(),
            ),
            number(
                b,
                "value",
                "금액",
                change.zip(price).map(|(c, p)| c.abs() * p),
                unit,
                0,
                no_price(),
            ),
            number(
                b,
                "holding_after",
                "거래 후 보유",
                num_of(item, "shares_after"),
                Unit::Shares,
                0,
                cause("NOT_STATED", "거래 후 보유 없음"),
            ),
        ];
        rows.push(row(receipt, person, cells));
    }
    let from_ledger = kept_rows.is_some();
    if let Some(kept_rows) = kept_rows {
        rows = kept_rows;
    }
    let mut t = table(
        "insider_trades",
        "shareholder",
        "임원 · 주요주주 거래 (KR 소유상황 보고 / US Form 4)",
        &["ownership"],
        vec![
            ("traded_on".into(), "거래일".into()),
            ("person".into(), "보고자".into()),
            ("role".into(), "지위".into()),
            (
                "transaction".into(),
                "거래 (매수 / 매도 / 부여 / 행사)".into(),
            ),
            ("shares".into(), "주식 수".into()),
            ("price".into(), "단가".into()),
            ("value".into(), "금액".into()),
            ("holding_after".into(), "거래 후 보유".into()),
        ],
        rows,
        from_ledger.then(|| {
            "최근 20건 (ownership.v1 — KR 임원·주요주주 소유 보고 / US Form 4 거래마다)".to_owned()
        }),
    );
    if t.rows.is_empty() {
        t.blank = Some(blank_cause(
            s,
            doc,
            "insider_trades",
            "임원·주요주주 소유 보고",
        ));
    }
    b.table(t);
}

fn institutional_holders(
    b: &mut Builder,
    s: &Sources,
    doc: &serde_json::Map<String, Value>,
    quote: Option<&Quote>,
) {
    let unit = currency(s.market);
    let Some(block) = doc_path(doc, &["institutional_ownership"]).filter(|v| v.is_object()) else {
        let mut t = table(
            "institutional_holders",
            "shareholder",
            "기관 보유 (13F)",
            &["ownership"],
            institution_columns(),
            Vec::new(),
            None,
        );
        // The section's own reason (no lake window before the cutoff, a quarter withheld because the
        // windows do not cover its filing deadline, no position) — never a bare blank.
        t.blank = Some(cause(
            "THIRTEEN_F_MISSING",
            section_reason(doc, "institutional_ownership").map_or_else(
                || "저장 분석에 13F 집계가 없음".to_owned(),
                |reason| format!("저장 분석에 13F 집계가 없음 — {reason}"),
            ),
        ));
        b.table(t);
        return;
    };
    let at = doc_at(s);
    let period = str_of(block, "report_period");
    let withheld: Vec<&str> = block
        .get("withheld_periods")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let shares_out = quote.and_then(|q| q.shares);
    let mut rows = Vec::new();
    for manager in block
        .get("top_managers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(15)
    {
        let name = str_of(manager, "manager_name");
        let key = manager
            .get("manager_cik")
            .and_then(Value::as_i64)
            .map_or_else(|| name.to_owned(), |cik| format!("cik{cik}"));
        let shares = num_of(manager, "reported_shares");
        let id = |col: &str| {
            format!(
                "OWN-13F-{}-{}",
                key.to_ascii_uppercase(),
                col.to_ascii_uppercase()
            )
        };
        let number = |b: &mut Builder,
                      col: &str,
                      label: &str,
                      value: Option<f64>,
                      unit: Unit,
                      d: u32,
                      why: Cause| {
            value
                .and_then(|v| {
                    b.number(Num {
                        id: id(col),
                        input: "ownership",
                        label: format!("13F {name} {label} ({period})"),
                        value: v,
                        unit,
                        decimals: d,
                        grade: A,
                        source: format!("SEC 13F-HR {period}"),
                        available_ns: at,
                    })
                })
                .ok_or(why)
        };
        let cells = vec![
            number(
                b,
                "shares",
                "보유 주식 수",
                shares,
                Unit::Shares,
                0,
                cause("NOT_STATED", "주식 수 없음"),
            ),
            number(
                b,
                "stake",
                "지분율 (보유 / 발행주식수)",
                shares.zip(shares_out).map(|(h, o)| h / o * 100.0),
                Unit::Pct,
                2,
                cause("SHARES_MISSING", "발행주식수 없음"),
            ),
            Err(cause(
                "THIRTEEN_F_PRIOR_NOT_READ",
                "관리자별 직전 분기 보유를 아직 싣지 않음 (집계 비교만 있음)",
            )),
            number(
                b,
                "value",
                "평가액",
                num_of(manager, "reported_value_usd"),
                unit,
                0,
                cause("NOT_STATED", "평가액 없음"),
            ),
            b.text(
                id("reported_for"),
                "ownership",
                format!("13F {name} 보고 분기말"),
                period,
                Unit::Date,
                A,
                format!("SEC 13F-HR {period}"),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_STATED", "보고 분기 없음")),
        ];
        rows.push(row(&key, name, cells));
    }
    b.table(table(
        "institutional_holders",
        "shareholder",
        "기관 보유 (13F)",
        &["ownership"],
        institution_columns(),
        rows,
        Some(format!(
            "13F 상위 보고 기관 · 보고 분기 {period} · 공개 {}{}",
            str_of(block, "published_through"),
            if withheld.is_empty() {
                String::new()
            } else {
                format!(
                    " · 미집계 분기 {} — lake 의 13F 데이터셋 창이 그 분기의 제출 기한(분기말+1~45일)을 \
                     다 덮지 않음",
                    withheld.join(", ")
                )
            }
        )),
    ));
}

/// The document's own reason for `section` (`evidence.sections[].blank_reason`), when it states one.
fn section_reason<'a>(doc: &'a serde_json::Map<String, Value>, section: &str) -> Option<&'a str> {
    doc.get("evidence")?
        .get("sections")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("section").and_then(Value::as_str) == Some(section))?
        .get("blank_reason")?
        .as_str()
        .filter(|reason| !reason.trim().is_empty())
}

fn institution_columns() -> Vec<(String, String)> {
    [
        ("shares", "보유 주식 수"),
        ("stake", "지분율"),
        ("change_shares", "직전 분기 대비"),
        ("value", "평가액"),
        ("reported_for", "보고 분기말"),
    ]
    .iter()
    .map(|(id, label)| ((*id).to_owned(), (*label).to_owned()))
    .collect()
}
