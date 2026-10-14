//! Section `dilution` (희석·오버행): the overhang, the convertible and warrant bonds, the rights
//! offerings and the lockup releases (layout `overhang`, `convertibles`, `equity_issues`,
//! `lockups`).
//!
//! KR bonds: the dilution ledger (`dilution.v1`, RPT-N4) — per series (bond × 회차) its issue
//! decision's terms and its latest later filing's state (a refixing, claims, an acquisition before
//! maturity): the outstanding face, the current price, the shares it converts into; the overhang
//! sums the live series (maturity not past, face left). An instrument the ledger does not hold
//! keeps the stored analysis's issue decisions, its outstanding cells blank with the ledger's
//! cause (a sum of decisions would overstate the overhang, so none is shown). US states its
//! potential shares as filed — the diluted EPS denominator's increment over the basic one (SEC
//! companyfacts) — a different measure, labelled as what it is. KR lockup releases are the
//! depository's schedule (KSD 의무예치, [`super::ksd`]): the lockups table and the overhang's
//! next release.

use std::collections::BTreeMap;

use serde_json::Value;
use stock_analysis::dilution::{Bond, DilutionRow, Event};
use stock_analysis::report::contract::{Cause, Grade, Row, Unit};
use stock_domain::market::MarketId;

use super::{
    currency, doc_array, doc_at, governance_none, ksd, local_today, num_of, price_decimals, str_of,
};
use crate::report::bundle::sources::{Sources, filed_instant_ns};
use crate::report::bundle::{Builder, Num, cause, row, table};

/// Why a ledger cell is blank: KR the ledger's own cause (not fetched yet, unreadable), US that the
/// ledger is KR's.
fn ledger(s: &Sources, what: &str) -> Cause {
    match &s.dilution {
        Err(c) if s.market == MarketId::Kr => cause(&c.code, format!("{what} — {}", c.detail)),
        _ => cause(
            "DILUTION_LEDGER_NOT_PRODUCED",
            format!("{what} — 미장은 KR 사채 희석 원장(dilution.v1) 대상이 아님"),
        ),
    }
}

/// The order of a series' filings: the day each is of, its receipt day, its receipt.
fn order(row: &DilutionRow) -> (i32, i32, &str) {
    (
        row.event_date.unwrap_or(row.filed_on),
        row.filed_on,
        &row.receipt_no,
    )
}

/// One series as known at the bundle's instant: its issue decision and, of its later filings,
/// the latest overall and the latest stating each value (a refixing that states only the counts
/// does not hide an earlier claims filing's balance).
struct Series<'a> {
    bond: Bond,
    series: &'a str,
    issue: Option<&'a DilutionRow>,
    last: Option<&'a DilutionRow>,
    outstanding: Option<&'a DilutionRow>,
    price: Option<&'a DilutionRow>,
    convertible: Option<&'a DilutionRow>,
}

impl<'a> Series<'a> {
    /// The face not yet converted and the filing stating it: the latest later filing stating
    /// one, else the issue's face.
    fn outstanding(&self) -> Option<(f64, &'a DilutionRow)> {
        self.outstanding
            .and_then(|row| row.outstanding.map(|v| (v, row)))
            .or_else(|| self.issue.and_then(|row| row.face_amount.map(|v| (v, row))))
    }

    /// The face at issue.
    fn face(&self) -> Option<f64> {
        self.issue
            .and_then(|row| row.face_amount)
            .or_else(|| self.last.and_then(|row| row.face_amount))
    }

    /// The current price and the filing stating it: the latest later filing stating one, else the
    /// issue's.
    fn price(&self) -> Option<(f64, &'a DilutionRow)> {
        self.price
            .and_then(|row| row.price.map(|v| (v, row)))
            .or_else(|| self.issue.and_then(|row| row.price.map(|v| (v, row))))
    }

    /// The shares the outstanding face converts into, the filing it rests on, and whether it is
    /// computed (outstanding ÷ price — a later balance than the latest stated count, an
    /// acquisition stating none).
    fn convertible(&self) -> Option<(f64, &'a DilutionRow, bool)> {
        let stated = self
            .convertible
            .and_then(|row| row.convertible_shares.map(|n| (n, row)));
        let newer_balance = match (self.outstanding, stated) {
            (Some(balance), Some((_, count))) => order(balance) > order(count),
            (Some(_), None) => true,
            (None, _) => false,
        };
        if newer_balance
            && let (Some((face, row)), Some((price, _))) = (self.outstanding(), self.price())
            && price > 0.0
        {
            return Some(((face / price).floor(), row, true));
        }
        stated.map(|(n, row)| (n, row, false)).or_else(|| {
            self.issue
                .and_then(|row| row.shares.map(|n| (n, row, false)))
        })
    }

    /// Live on `today` (Date32): the maturity not past (or unstated) and a face left.
    fn live(&self, today: i32) -> bool {
        self.issue
            .and_then(|row| row.matures_on)
            .is_none_or(|matures| matures >= today)
            && self.outstanding().is_none_or(|(face, _)| face > 0.0)
    }

    /// The decision's day (the latest filing's when no decision is held).
    fn decided(&self) -> i32 {
        self.issue
            .or(self.last)
            .map_or(0, |row| row.event_date.unwrap_or(row.filed_on))
    }
}

/// The ledger's series known at `as_of_ns`.
fn series_of(rows: &[DilutionRow], as_of_ns: i64) -> Vec<Series<'_>> {
    let newer = |slot: Option<&DilutionRow>, row: &DilutionRow| {
        slot.is_none_or(|held| order(row) > order(held))
    };
    let mut by: BTreeMap<(Bond, &str), Series<'_>> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.available_at_ns <= as_of_ns) {
        let entry = by.entry((row.bond, row.series.as_str())).or_insert(Series {
            bond: row.bond,
            series: &row.series,
            issue: None,
            last: None,
            outstanding: None,
            price: None,
            convertible: None,
        });
        if row.event == Event::Issue {
            if newer(entry.issue, row) {
                entry.issue = Some(row);
            }
            continue;
        }
        if newer(entry.last, row) {
            entry.last = Some(row);
        }
        if row.outstanding.is_some() && newer(entry.outstanding, row) {
            entry.outstanding = Some(row);
        }
        if row.price.is_some() && newer(entry.price, row) {
            entry.price = Some(row);
        }
        if row.convertible_shares.is_some() && newer(entry.convertible, row) {
            entry.convertible = Some(row);
        }
    }
    by.into_values().collect()
}

/// The listed shares on `today` (the PIT history), for a dilution share.
fn listed(s: &Sources, today: chrono::NaiveDate) -> Option<f64> {
    s.shares
        .as_ref()
        .ok()?
        .iter()
        .rev()
        .find(|(day, shares)| *day <= today && *shares > 0.0)
        .map(|(_, shares)| *shares)
}

fn bond_name(bond: Bond) -> &'static str {
    match bond {
        Bond::Cb => "CB (전환사채)",
        Bond::Bw => "BW (신주인수권부사채)",
        Bond::Eb => "EB (교환사채)",
    }
}

/// An exchangeable bond issues no new shares (it exchanges into existing ones — the issuer's
/// treasury shares or another company's): not in a dilution figure.
fn no_new_shares() -> Cause {
    cause(
        "NOT_APPLICABLE",
        "교환사채 — 기존 주식과의 교환이라 신주 희석이 아님 (교환대상은 종류 칸)",
    )
}

/// The KR convertibles from the ledger (module doc): live series first, then the newest decision.
#[allow(clippy::too_many_lines)]
fn convertibles_kr(b: &mut Builder, s: &Sources, all: &[Series<'_>]) -> Vec<Row> {
    let today = local_today(s);
    let today32 = stock_analysis::time::date32(today);
    let shares_now = listed(s, today);
    let unit = currency(s.market);
    let mut series: Vec<&Series<'_>> = all.iter().collect();
    series.sort_by_key(|one| (!one.live(today32), std::cmp::Reverse(one.decided())));
    let mut rows = Vec::new();
    for one in series.into_iter().take(12) {
        let Some(anchor) = one.issue.or(one.last) else {
            continue;
        };
        let receipt = anchor.receipt_no.as_str();
        let id = |col: &str| format!("DIL-{receipt}-{}", col.to_ascii_uppercase());
        let name = format!("{} 제{}회", bond_name(one.bond), one.series);
        let later = one.last.is_some();
        // Where a value comes from: the issue decision, or a later filing of its day.
        let origin = |row: &DilutionRow| -> (String, String) {
            if row.event == Event::Issue {
                (
                    format!("DART 주요사항보고서 {}", row.receipt_no),
                    if later {
                        "발행 결정 — 이후 공시에 이 값 없음".to_owned()
                    } else {
                        "발행 때 — 이후 조정·청구·만기전취득 공시 없음".to_owned()
                    },
                )
            } else {
                (
                    format!(
                        "{} {}",
                        row.text.as_deref().unwrap_or("거래소공시"),
                        row.receipt_no
                    ),
                    format!(
                        "{} 공시 기준",
                        stock_analysis::time::date_label(row.event_date.unwrap_or(row.filed_on))
                    ),
                )
            }
        };
        let text = |b: &mut Builder,
                    col: &str,
                    label: &str,
                    value: Option<String>,
                    unit: Unit,
                    from: Option<&DilutionRow>| {
            match (value, from) {
                (Some(value), Some(row)) => {
                    let (source, _) = origin(row);
                    b.text(
                        id(col),
                        "dilution",
                        format!("{name} {label}"),
                        &value,
                        unit,
                        Grade::A,
                        source,
                        None,
                        row.available_at_ns,
                    )
                    .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned()))
                }
                _ => Err(cause("NOT_STATED", format!("공시에 {label} 없음"))),
            }
        };
        let number = |b: &mut Builder,
                      col: &str,
                      label: &str,
                      value: Option<(f64, &DilutionRow)>,
                      unit: Unit,
                      decimals: u32| {
            match value {
                Some((value, row)) => {
                    let (source, stated) = origin(row);
                    b.number(Num {
                        id: id(col),
                        input: "dilution",
                        label: format!("{name} {label} ({stated})"),
                        value,
                        unit,
                        decimals,
                        grade: Grade::A,
                        source,
                        available_ns: row.available_at_ns,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned()))
                }
                None => Err(cause("NOT_STATED", format!("공시에 {label} 없음"))),
            }
        };
        let day = |value: Option<i32>| value.map(stock_analysis::time::date_label);
        let issued = one.issue.and_then(|row| {
            row.paid_on
                .map(|d| (d, "납입일"))
                .or(row.event_date.map(|d| (d, "결정일")))
        });
        let outstanding = match (one.outstanding(), one.face()) {
            (Some((left, _)), Some(face)) if left > face + 0.5 => Err(cause(
                "DILUTION_BALANCE_INCONSISTENT",
                format!(
                    "미전환 잔액 {left:.0} 이 발행 권면총액 {face:.0} 보다 큼 — 공시 누락·정정 의심"
                ),
            )),
            (left, _) => number(b, "outstanding", "미전환 잔액", left, unit, 0),
        };
        let convertible = one.convertible();
        let instrument = match (one.bond, one.issue.and_then(|row| row.text.as_deref())) {
            (Bond::Eb, Some(words)) => match words.split_once("교환대상 ") {
                Some((_, target)) => format!("{} — 교환대상 {target}", bond_name(one.bond)),
                None => bond_name(one.bond).to_owned(),
            },
            _ => bond_name(one.bond).to_owned(),
        };
        let cells = vec![
            text(
                b,
                "instrument",
                "종류",
                Some(instrument),
                Unit::Text,
                Some(anchor),
            ),
            text(
                b,
                "issued_on",
                issued.map_or("발행일", |(_, what)| what),
                day(issued.map(|(d, _)| d)),
                Unit::Date,
                one.issue,
            ),
            outstanding,
            number(
                b,
                "conversion_price",
                "현 전환·행사·교환가",
                one.price(),
                unit,
                price_decimals(s.market),
            ),
            number(
                b,
                "refix_floor",
                "리픽싱 하한",
                one.issue.and_then(|row| row.refix_floor.map(|v| (v, row))),
                unit,
                price_decimals(s.market),
            ),
            text(
                b,
                "convertible_from",
                "전환·행사·교환 청구 시작일",
                day(one.issue.and_then(|row| row.convertible_from)),
                Unit::Date,
                one.issue,
            ),
            text(
                b,
                "matures_on",
                "만기",
                day(one.issue.and_then(|row| row.matures_on)),
                Unit::Date,
                one.issue,
            ),
            number(
                b,
                "shares_if_converted",
                match convertible {
                    Some((_, _, true)) => "전환 시 주식 수 — 잔액 ÷ 전환가, 코드 계산",
                    _ => "전환 시 주식 수",
                },
                convertible.map(|(n, row, _)| (n, row)),
                Unit::Shares,
                0,
            ),
            match (one.bond, convertible, shares_now) {
                (Bond::Eb, _, _) => Err(no_new_shares()),
                (_, Some((n, row, _)), Some(listed)) => number(
                    b,
                    "dilution",
                    "희석률 — 전환 시 주식 수 ÷ 상장주식수",
                    Some((n / listed * 100.0, row)),
                    Unit::Pct,
                    1,
                ),
                (_, None, _) => Err(cause("NOT_STATED", "전환 시 주식 수 없음")),
                (_, _, None) => Err(cause("SHARES_HISTORY_MISSING", "상장주식수 없음")),
            },
        ];
        rows.push(row(receipt, &name, cells));
    }
    rows
}

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    let ledger_rows: Option<Vec<Series<'_>>> = match (s.market, &s.dilution) {
        (MarketId::Kr, Ok(rows)) => Some(series_of(rows, s.as_of_ns)),
        _ => None,
    };
    match (&ledger_rows, &s.dilution) {
        (Some(_), _) => b.ok("dilution"),
        (None, Err(c)) if s.market == MarketId::Kr => {
            b.missing("dilution", &c.code, c.detail.clone());
        }
        (None, _) => b.missing(
            "dilution",
            "DILUTION_LEDGER_NOT_PRODUCED",
            "미장은 KR 사채 희석 원장(dilution.v1) 대상이 아님 — 잠재 주식은 SEC companyfacts 희석 EPS 분모",
        ),
    }
    if s.market == MarketId::Kr {
        let today = local_today(s);
        let schedule = ksd::schedule(b, s, today);
        lockups_kr(b, &schedule);
        overhang_kr(b, s, &schedule, ledger_rows.as_deref());
    } else {
        let mut t = table(
            "lockups",
            "dilution",
            "보호예수 해제 일정",
            &["dilution", "calendar"],
            lockup_columns(),
            Vec::new(),
            None,
        );
        t.blank = Some(cause(
            "LOCKUP_NOT_READ",
            "US 보호예수(lock-up) 해제일은 읽는 원천이 없음",
        ));
        b.table(t);
    }
    let columns = || -> Vec<(String, String)> {
        vec![
            ("instrument".into(), "종류 (CB / BW / EB)".into()),
            ("issued_on".into(), "발행일".into()),
            ("outstanding".into(), "미전환 잔액".into()),
            ("conversion_price".into(), "현 전환가".into()),
            ("refix_floor".into(), "리픽싱 하한".into()),
            ("convertible_from".into(), "전환 가능일".into()),
            ("matures_on".into(), "만기".into()),
            ("shares_if_converted".into(), "전환 시 주식 수".into()),
            ("dilution".into(), "희석률".into()),
        ]
    };
    if let Some(series) = &ledger_rows {
        let rows = convertibles_kr(b, s, series);
        b.table(table(
            "convertibles",
            "dilution",
            "전환사채 · 신주인수권부사채 · 교환사채",
            &["dilution"],
            columns(),
            rows,
            Some(
                "살아 있는 회차 먼저 · 회차마다 발행 결정과 최근 조정·청구·만기전취득 공시의 상태 (dilution.v1). 만기전 취득 사채의 재매각(자율공시)은 다음 조정·청구 공시 전까지 잔액에 없음"
                    .into(),
            ),
        ));
    }
    let Ok(doc) = &s.doc else {
        return;
    };
    if s.market == MarketId::Us {
        overhang_us(b, s, doc);
    }
    let events = doc_array(doc, &["governance", "dilution_events"]);
    let bonds: Vec<&Value> = events
        .iter()
        .copied()
        .filter(|e| {
            matches!(
                str_of(e, "kind"),
                "CONVERTIBLE_BOND" | "WARRANT_BOND" | "EXCHANGEABLE_BOND"
            )
        })
        .take(12)
        .collect();
    let issues: Vec<&Value> = events
        .iter()
        .copied()
        .filter(|e| str_of(e, "kind") == "RIGHTS_OFFERING")
        .take(10)
        .collect();
    let at = doc_at(s);
    let unit = currency(s.market);
    let mut bond_rows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    // With the ledger, its table stands; the stored analysis's decisions are the fallback.
    let bonds = if ledger_rows.is_some() {
        Vec::new()
    } else {
        bonds
    };
    for e in bonds {
        let receipt = str_of(e, "receipt_no");
        if receipt.is_empty() || !seen.insert(receipt) {
            continue;
        }
        let when = filed_instant_ns(str_of(e, "filed_date"))
            .unwrap_or(at)
            .min(at);
        let id = |col: &str| format!("DIL-{receipt}-{}", col.to_ascii_uppercase());
        let source = format!("DART 주요사항보고서 {receipt}");
        let instrument = match str_of(e, "kind") {
            "CONVERTIBLE_BOND" => "CB (전환사채)",
            "WARRANT_BOND" => "BW (신주인수권부사채)",
            _ => "EB (교환사채)",
        };
        let text = |b: &mut Builder, col: &str, label: &str, value: &str, unit: Unit| {
            b.text(
                id(col),
                "dilution",
                format!("{receipt} {label}"),
                value,
                unit,
                Grade::A,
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
                            id: id(col),
                            input: "dilution",
                            label: format!("{receipt} {label}"),
                            value: v,
                            unit,
                            decimals: d,
                            grade: Grade::A,
                            source: source.clone(),
                            available_ns: when,
                        })
                    })
                    .ok_or_else(|| cause("NOT_STATED", format!("공시에 {label} 없음")))
            };
        let cells = vec![
            text(b, "instrument", "종류", instrument, Unit::Text),
            Err(ledger(s, "발행(납입)일 — 결정일은 공시 표")),
            Err(ledger(s, "미전환 잔액")),
            number(
                b,
                "conversion_price",
                "발행 때 전환가",
                num_of(e, "conversion_price"),
                unit,
                price_decimals(s.market),
            ),
            number(
                b,
                "refix_floor",
                "리픽싱 하한",
                num_of(e, "refix_floor_price"),
                unit,
                price_decimals(s.market),
            ),
            Err(ledger(s, "전환 가능일")),
            Err(ledger(s, "만기")),
            number(
                b,
                "shares_if_converted",
                "발행 때 전환 시 주식 수",
                num_of(e, "new_shares"),
                Unit::Shares,
                0,
            ),
            number(
                b,
                "dilution",
                "발행 때 희석률 (총 주식 대비)",
                num_of(e, "shares_vs_total_pct"),
                Unit::Pct,
                1,
            ),
        ];
        bond_rows.push(row(receipt, instrument, cells));
    }
    if ledger_rows.is_none() {
        let mut t = table(
            "convertibles",
            "dilution",
            "전환사채 · 신주인수권부사채 · 교환사채",
            &["dilution"],
            columns(),
            bond_rows,
            Some("발행 결정 공시의 값 (저장 분석) — 이 종목은 희석 원장에 아직 없음".into()),
        );
        if t.rows.is_empty() {
            t.blank = Some(match (s.market, &s.dilution) {
                (MarketId::Kr, Err(c)) => cause(&c.code, c.detail.clone()),
                _ => governance_none(doc, "dilution_events", "CB·BW 발행 결정"),
            });
        }
        b.table(t);
    }
    let mut issue_rows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for e in issues {
        let receipt = str_of(e, "receipt_no");
        if receipt.is_empty() || !seen.insert(receipt) {
            continue;
        }
        let when = filed_instant_ns(str_of(e, "filed_date"))
            .unwrap_or(at)
            .min(at);
        let id = |col: &str| format!("DIL-{receipt}-{}", col.to_ascii_uppercase());
        let source = format!("DART 유상증자결정 {receipt}");
        let decided = {
            let d = str_of(e, "decided_date");
            if d.is_empty() {
                str_of(e, "filed_date")
            } else {
                d
            }
        };
        let text = |b: &mut Builder, col: &str, label: &str, value: &str, unit: Unit| {
            b.text(
                id(col),
                "dilution",
                format!("{receipt} {label}"),
                value,
                unit,
                Grade::A,
                source.clone(),
                None,
                when,
            )
            .ok_or_else(|| cause("NOT_STATED", format!("공시에 {label} 없음")))
        };
        let number =
            |b: &mut Builder, col: &str, label: &str, value: Option<f64>, unit: Unit, d: u32| {
                value
                    .and_then(|v| {
                        b.number(Num {
                            id: id(col),
                            input: "dilution",
                            label: format!("{receipt} {label}"),
                            value: v,
                            unit,
                            decimals: d,
                            grade: Grade::A,
                            source: source.clone(),
                            available_ns: when,
                        })
                    })
                    .ok_or_else(|| cause("NOT_STATED", format!("공시에 {label} 없음")))
            };
        let cells = vec![
            text(b, "decided_on", "결정일", decided, Unit::Date),
            text(b, "method", "방식", str_of(e, "issue_method"), Unit::Text),
            number(
                b,
                "shares",
                "새 주식 수",
                num_of(e, "new_shares"),
                Unit::Shares,
                0,
            ),
            Err(cause(
                "NOT_STATED",
                "결정 공시의 발행가는 아직 싣지 않음 (확정 공시 뒤)",
            )),
            number(
                b,
                "amount",
                "모집 금액",
                num_of(e, "face_amount_krw"),
                unit,
                0,
            ),
            number(
                b,
                "dilution",
                "희석률 (기존 주식 대비)",
                num_of(e, "shares_vs_total_pct"),
                Unit::Pct,
                1,
            ),
        ];
        issue_rows.push(row(receipt, str_of(e, "issue_method"), cells));
    }
    let mut t = table(
        "equity_issues",
        "dilution",
        "유상증자",
        &["dilution"],
        vec![
            ("decided_on".into(), "결정일".into()),
            ("method".into(), "방식".into()),
            ("shares".into(), "주식 수".into()),
            ("price".into(), "발행가".into()),
            ("amount".into(), "금액".into()),
            ("dilution".into(), "희석률".into()),
        ],
        issue_rows,
        None,
    );
    if t.rows.is_empty() {
        t.blank = Some(governance_none(doc, "dilution_events", "유상증자 결정"));
    }
    b.table(t);
}

/// US: the potential shares as filed — the latest period's diluted weighted shares over the basic
/// ones (`governance.dilution_proxies`, SEC companyfacts); the conversion and lockup dates are
/// not read for US.
fn overhang_us(b: &mut Builder, s: &Sources, doc: &serde_json::Map<String, Value>) {
    let at = doc_at(s);
    let latest = doc_array(doc, &["governance", "dilution_proxies"])
        .into_iter()
        .max_by(|x, y| {
            (str_of(x, "period_end"), str_of(x, "filed_date"))
                .cmp(&(str_of(y, "period_end"), str_of(y, "filed_date")))
        });
    let Some(p) = latest else {
        return;
    };
    let (start, end) = (str_of(p, "period_start"), str_of(p, "period_end"));
    let when = filed_instant_ns(str_of(p, "filed_date"))
        .unwrap_or(at)
        .min(at);
    let source = format!(
        "SEC companyfacts {} (희석·기본 가중평균 주식수)",
        str_of(p, "accession_number")
    );
    let anti = num_of(p, "antidilutive_excluded_shares")
        .map(|n| format!(", 반희석으로 빠진 {n:.0}주 별도"))
        .unwrap_or_default();
    let mut number = |id: &str, label: String, value: Option<f64>, unit: Unit, d: u32| {
        value
            .and_then(|v| {
                b.number(Num {
                    id: id.into(),
                    input: "dilution",
                    label,
                    value: v,
                    unit,
                    decimals: d,
                    grade: Grade::A,
                    source: source.clone(),
                    available_ns: when,
                })
            })
            .ok_or_else(|| cause("NOT_STATED", "희석 주식수 보고에 값 없음"))
    };
    let rows = vec![
        row(
            "potential_shares",
            "잠재 주식",
            vec![number(
                "DIL-US-POTENTIAL-SHARES",
                format!("잠재 주식 — 희석 EPS 분모 증가분 ({start} ~ {end} 가중평균{anti})"),
                num_of(p, "incremental_dilutive_shares"),
                Unit::Shares,
                0,
            )],
        ),
        row(
            "potential_dilution",
            "잠재 희석률",
            vec![number(
                "DIL-US-POTENTIAL-PCT",
                format!("잠재 희석률 — 희석 ÷ 기본 가중평균 주식수 − 1 ({start} ~ {end})"),
                num_of(p, "dilution_pct"),
                Unit::Pct,
                2,
            )],
        ),
        row(
            "next_conversion_on",
            "다음 전환 가능일",
            vec![Err(ledger(
                s,
                "다음 전환 가능일 — US 전환증권 조건은 공시 주석 원문",
            ))],
        ),
        row(
            "next_lockup_on",
            "다음 보호예수 해제일",
            vec![Err(cause(
                "LOCKUP_NOT_READ",
                "US 보호예수(lock-up) 해제일은 읽는 원천이 없음",
            ))],
        ),
    ];
    b.table(table(
        "overhang",
        "dilution",
        "오버행",
        &["dilution", "calendar"],
        vec![("value".into(), "값".into())],
        rows,
        Some("US 잠재 주식 = 희석 EPS 분모의 증가분(보고된 희석 효과) — KR 의 CB·BW 미전환 잔량과 다른 척도".into()),
    ));
}

fn lockup_columns() -> Vec<(String, String)> {
    vec![
        ("released_on".into(), "해제일".into()),
        ("holder_kind".into(), "예치 사유".into()),
        ("shares".into(), "주식 수".into()),
        ("share_of_listed".into(), "발행주식 대비".into()),
    ]
}

/// KR: the depository's deposit releases ahead (KSD 의무예치), nearest first.
fn lockups_kr(b: &mut Builder, schedule: &Result<ksd::Schedule, Cause>) {
    let mut t = table(
        "lockups",
        "dilution",
        "보호예수 해제 일정",
        &["dilution", "calendar"],
        lockup_columns(),
        Vec::new(),
        Some("예탁원 의무예치(KIS 예탁원 일정) — 해제일 = 예치 기간의 끝".into()),
    );
    match schedule {
        Ok(schedule) => {
            for release in schedule.releases.iter().take(12) {
                t.rows.push(row(
                    &release.key,
                    &format!("{} 해제", release.on),
                    vec![
                        release.released_on.clone(),
                        release.holder_kind.clone(),
                        release.shares.clone(),
                        release.share_of_listed.clone(),
                    ],
                ));
            }
            if t.rows.is_empty() {
                t.blank = Some(cause(
                    "NONE_SCHEDULED",
                    "예탁원 일정에 앞으로의 의무보호예수 해제 없음",
                ));
            }
        }
        Err(c) => t.blank = Some(c.clone()),
    }
    b.table(t);
}

/// KR: the overhang — the live series' potential shares, their share of the listed shares and the
/// next conversion window's start (the ledger's), the next lockup release (the depository's).
#[allow(clippy::too_many_lines)]
fn overhang_kr(
    b: &mut Builder,
    s: &Sources,
    schedule: &Result<ksd::Schedule, Cause>,
    series: Option<&[Series<'_>]>,
) {
    let next_lockup = match schedule {
        Ok(schedule) => schedule
            .releases
            .first()
            .map(|release| release.released_on.clone())
            .unwrap_or_else(|| {
                Err(cause(
                    "NONE_SCHEDULED",
                    "예탁원 일정에 앞으로의 의무보호예수 해제 없음",
                ))
            }),
        Err(c) => Err(c.clone()),
    };
    let today = local_today(s);
    let today32 = stock_analysis::time::date32(today);
    let (potential, share, next) = match series {
        None => (
            Err(ledger(s, "미전환 잔량에서 나오는 잠재 주식")),
            Err(ledger(s, "잠재 희석률")),
            Err(ledger(s, "다음 전환 가능일")),
        ),
        Some(series) => {
            // CB · BW only: an exchangeable bond issues no new shares (`no_new_shares`).
            let live: Vec<&Series<'_>> = series
                .iter()
                .filter(|one| one.bond != Bond::Eb && one.live(today32))
                .collect();
            let when = live
                .iter()
                .flat_map(|one| one.issue.into_iter().chain(one.last))
                .map(|row| row.available_at_ns)
                .max()
                .unwrap_or(0);
            let counts: Option<Vec<f64>> = live
                .iter()
                .map(|one| one.convertible().map(|(n, _, _)| n))
                .collect();
            let source = "희석 원장 (dilution.v1 — 발행 결정·조정·청구·만기전취득 공시)";
            let potential = match &counts {
                Some(counts) => b
                    .number(Num {
                        id: "DIL-OVERHANG-SHARES".into(),
                        input: "dilution",
                        label: format!(
                            "잠재 주식 수 합계 — 살아 있는 CB·BW {}개 회차의 전환 시 주식 수 (EB 제외 — 기존 주식 교환)",
                            counts.len()
                        ),
                        value: counts.iter().sum(),
                        unit: Unit::Shares,
                        decimals: 0,
                        grade: Grade::A,
                        source: source.into(),
                        available_ns: when,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", "잠재 주식 수")),
                None => Err(cause(
                    "NOT_STATED",
                    "살아 있는 회차 중 전환 시 주식 수를 모르는 회차가 있음",
                )),
            };
            let share = match (&counts, listed(s, today)) {
                (Some(counts), Some(listed)) => b
                    .number(Num {
                        id: "DIL-OVERHANG-PCT".into(),
                        input: "dilution",
                        label: "잠재 희석률 — 잠재 주식 수 ÷ 상장주식수".into(),
                        value: counts.iter().sum::<f64>() / listed * 100.0,
                        unit: Unit::Pct,
                        decimals: 1,
                        grade: Grade::A,
                        source: source.into(),
                        available_ns: when,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", "잠재 희석률")),
                (None, _) => Err(cause("NOT_STATED", "잠재 주식 수 없음")),
                (_, None) => Err(cause("SHARES_HISTORY_MISSING", "상장주식수 없음")),
            };
            let starts: Vec<i32> = live
                .iter()
                .filter_map(|one| one.issue.and_then(|row| row.convertible_from))
                .collect();
            let ahead = starts.iter().copied().filter(|day| *day > today32).min();
            let next = match (ahead, starts.iter().copied().min()) {
                (Some(day), _) => b
                    .text(
                        "DIL-OVERHANG-NEXT".into(),
                        "dilution",
                        "다음 전환·행사 청구 시작일".into(),
                        &stock_analysis::time::date_label(day),
                        Unit::Date,
                        Grade::A,
                        source.into(),
                        None,
                        when,
                    )
                    .ok_or_else(|| cause("NOT_COMPUTABLE", "다음 전환 가능일")),
                (None, Some(day)) => b
                    .text(
                        "DIL-OVERHANG-NEXT".into(),
                        "dilution",
                        "이미 전환·행사 청구 기간 — 가장 이른 시작일".into(),
                        &stock_analysis::time::date_label(day),
                        Unit::Date,
                        Grade::A,
                        source.into(),
                        None,
                        when,
                    )
                    .ok_or_else(|| cause("NOT_COMPUTABLE", "다음 전환 가능일")),
                (None, None) if live.is_empty() => Err(cause(
                    "NONE_OUTSTANDING",
                    "살아 있는 CB·BW 회차 없음 (만기 지났거나 잔액 0; EB 는 신주 희석이 아님)",
                )),
                (None, None) => Err(cause("NOT_STATED", "발행 결정에 청구 기간 시작일 없음")),
            };
            (potential, share, next)
        }
    };
    let rows = vec![
        row("potential_shares", "잠재 주식", vec![potential]),
        row("potential_dilution", "잠재 희석률", vec![share]),
        row("next_conversion_on", "다음 전환 가능일", vec![next]),
        row("next_lockup_on", "다음 보호예수 해제일", vec![next_lockup]),
    ];
    b.table(table(
        "overhang",
        "dilution",
        "오버행",
        &["dilution", "calendar"],
        vec![("value".into(), "값".into())],
        rows,
        None,
    ));
}
