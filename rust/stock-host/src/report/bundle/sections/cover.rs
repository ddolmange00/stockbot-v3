//! Section `cover` (투자 요약): the price snapshot and the fair value per scenario (layout
//! `cover_snapshot`, `cover_fair_value`; its assumption table is made with the valuation). Every
//! cell cites a fact another section made — the cover states nothing of its own.

use stock_analysis::report::contract::{Cause, Grade, Unit};
use stock_domain::market::MarketId;

use super::valuation::Fair;
use super::{Quote, b_id};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, Num, cause, row, table};

/// The foreign ownership (RPT-N7): KIS's current-price `frgn_hldn_qty` as last observed
/// (`kr_status`, by its name the shares foreign holders hold) over the listed shares of that day.
fn foreign_ownership(b: &mut Builder, s: &Sources) -> Result<String, Cause> {
    let foreign = s.foreign.as_ref().map_err(Clone::clone)?;
    let held = foreign.held_shares.ok_or_else(|| {
        cause(
            "FOREIGN_FIELD_MISSING",
            format!(
                "외국인 보유 주식 수 — {} 관측에 이 칸이 비어 있음",
                foreign.day
            ),
        )
    })?;
    let shares = s.shares.as_ref().map_err(Clone::clone)?;
    let (listed_day, listed) = shares
        .iter()
        .rev()
        .find(|(day, shares)| *day <= foreign.day && *shares > 0.0)
        .copied()
        .ok_or_else(|| {
            cause(
                "SHARES_HISTORY_MISSING",
                format!("{} 이전 상장주식수 없음", foreign.day),
            )
        })?;
    b.number(Num {
        id: "COVER-FOREIGN-OWN".into(),
        input: "quote",
        label: format!(
            "외국인 지분율 ({} 관측 · KIS 현재가 frgn_hldn_qty ÷ {listed_day} 상장주식수 — 보유 주식 수의 뜻은 칸 이름 기준, 실응답 대조 전)",
            foreign.day
        ),
        value: held / listed * 100.0,
        unit: Unit::Pct,
        decimals: 2,
        grade: Grade::B,
        source: "KIS 현재가 frgn_hldn_qty (features kr_status) ÷ 상장주식수 (instrument_reference)"
            .into(),
        available_ns: foreign.available_ns,
    })
    .ok_or_else(|| cause("NOT_COMPUTABLE", "외국인 지분율"))
}

pub(super) fn fill(b: &mut Builder, s: &Sources, quote: Option<&Quote>, fair: Option<Fair>) {
    if quote.is_none() {
        // `quote` is missing with its cause; shaping blanks both tables with it.
        return;
    }
    let cite = |b: &Builder, id: &str, why: &str| -> Result<String, Cause> {
        b_id(b, id, cause("NOT_COMPUTABLE", why.to_owned()))
    };
    let mut rows = vec![
        row("price", "현재가", vec![cite(b, "Q-CLOSE", "종가 없음")]),
        row(
            "market_cap",
            "시가총액",
            vec![cite(b, "Q-MCAP", "발행주식수 없음")],
        ),
        row(
            "shares_outstanding",
            "상장주식수",
            vec![cite(b, "Q-SHARES", "발행주식수 없음")],
        ),
        row(
            "high_52w",
            "52주 최고",
            vec![cite(b, "Q-52W-HIGH", "일봉 없음")],
        ),
        row(
            "low_52w",
            "52주 최저",
            vec![cite(b, "Q-52W-LOW", "일봉 없음")],
        ),
        row(
            "position_52w",
            "52주 위치",
            vec![cite(b, "Q-52W-POS", "52주 범위가 한 값")],
        ),
        row(
            "value_traded_20d",
            "20일 평균 거래대금",
            vec![cite(b, "Q-VALUE-20D", "20거래일 일봉이 모자람")],
        ),
        row(
            "per",
            "PER",
            vec![cite(b, "VAL-PER", "PER 없음 — 밸류에이션 표의 원인 참조")],
        ),
        row(
            "pbr",
            "PBR",
            vec![cite(b, "VAL-PBR", "PBR 없음 — 밸류에이션 표의 원인 참조")],
        ),
        row(
            "dividend_yield",
            "배당수익률",
            vec![cite(
                b,
                "DIV-YIELD-NOW",
                "배당 기록 없음 — 배당 표의 원인 참조",
            )],
        ),
    ];
    if s.market == MarketId::Kr {
        rows.push(row(
            "foreign_ownership",
            "외국인 지분율",
            vec![foreign_ownership(b, s)],
        ));
    }
    b.table(table(
        "cover_snapshot",
        "cover",
        "주가 정보",
        &["quote", "valuation", "dividends", "shorting"],
        vec![("value".into(), "값".into())],
        rows,
        None,
    ));
    let rows = match fair {
        Some(Fair { ids, gaps }) => vec![
            row(
                "fair",
                "적정가 (방법별 값의 중앙값)",
                ids.into_iter().map(Ok).collect(),
            ),
            row(
                "gap",
                "현재가 대비 괴리",
                gaps.into_iter()
                    .map(|g| g.ok_or_else(|| cause("NOT_COMPUTABLE", "괴리")))
                    .collect(),
            ),
        ],
        None => {
            let none = || {
                cause(
                    "VALUATION_NO_METHOD",
                    "값을 낸 평가 방법이 없음 — 밸류에이션 표의 원인 참조",
                )
            };
            vec![
                row(
                    "fair",
                    "적정가 (방법별 값의 중앙값)",
                    (0..3).map(|_| Err(none())).collect(),
                ),
                row(
                    "gap",
                    "현재가 대비 괴리",
                    (0..3).map(|_| Err(none())).collect(),
                ),
            ]
        }
    };
    b.table(table(
        "cover_fair_value",
        "cover",
        "시나리오별 적정가",
        &["quote", "valuation"],
        vec![
            ("bear".into(), "약세".into()),
            ("base".into(), "기본".into()),
            ("bull".into(), "강세".into()),
        ],
        rows,
        None,
    ));
}
