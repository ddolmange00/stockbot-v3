//! Section `dilution` (희석·오버행): the overhang, the convertible and warrant bonds, the rights
//! offerings and the lockup releases (layout `overhang`, `convertibles`, `equity_issues`,
//! `lockups`).
//!
//! The issue decisions are read (KR DART 주요사항보고서 in the stored analysis); what is still
//! outstanding — conversions, refixings, the convertible-from dates, the lockup releases — is
//! the dilution ledger's (`dilution.v1`, N4), blank with that cause until it is produced: a sum
//! of decisions would overstate the overhang, so none is shown. US states its potential shares
//! as filed — the diluted EPS denominator's increment over the basic one (SEC companyfacts) — a
//! different measure, labelled as what it is. KR lockup releases are the depository's schedule
//! (KSD 의무예치, [`super::ksd`]): the lockups table and the overhang's next release.

use serde_json::Value;
use stock_analysis::report::contract::{Cause, Grade, Unit};
use stock_domain::market::MarketId;

use super::{currency, doc_array, doc_at, governance_none, ksd, num_of, price_decimals, str_of};
use crate::report::bundle::sources::{Sources, filed_instant_ns};
use crate::report::bundle::{Builder, Num, cause, row, table};

fn ledger(what: &str) -> Cause {
    cause(
        "DILUTION_LEDGER_NOT_PRODUCED",
        format!("{what} — 전환·리픽싱·전환 가능일 추적(dilution.v1, N4)이 아직 없음"),
    )
}

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    b.missing(
        "dilution",
        "DILUTION_LEDGER_NOT_PRODUCED",
        "희석 원장(dilution.v1, N4)이 아직 생산되지 않음 — 발행 결정·예탁원 의무예치만 읽음",
    );
    if s.market == MarketId::Kr {
        let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(s.as_of_ns).date_naive();
        let schedule = ksd::schedule(b, s, today);
        lockups_kr(b, &schedule);
        overhang_kr(b, &schedule);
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
            Err(ledger("발행(납입)일 — 결정일은 공시 표")),
            Err(ledger("미전환 잔액")),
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
            Err(ledger("전환 가능일")),
            Err(ledger("만기")),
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
    let mut t = table(
        "convertibles",
        "dilution",
        "전환사채 · 신주인수권부사채 · 교환사채",
        &["dilution"],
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
        ],
        bond_rows,
        Some("발행 결정 공시의 값 — 이후 전환·리픽싱은 희석 원장(N4) 뒤".into()),
    );
    if t.rows.is_empty() {
        t.blank = Some(governance_none(doc, "dilution_events", "CB·BW 발행 결정"));
    }
    b.table(t);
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

/// KR: the overhang — the potential shares and the next conversion are the ledger's (N4), the
/// next lockup release the depository's.
fn overhang_kr(b: &mut Builder, schedule: &Result<ksd::Schedule, Cause>) {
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
    let rows = vec![
        row(
            "potential_shares",
            "잠재 주식",
            vec![Err(ledger("미전환 잔량에서 나오는 잠재 주식"))],
        ),
        row(
            "potential_dilution",
            "잠재 희석률",
            vec![Err(ledger("잠재 희석률"))],
        ),
        row(
            "next_conversion_on",
            "다음 전환 가능일",
            vec![Err(ledger("다음 전환 가능일"))],
        ),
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
