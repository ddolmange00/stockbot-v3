//! Section `cover` (투자 요약): the price snapshot and the fair value per scenario (layout
//! `cover_snapshot`, `cover_fair_value`; its assumption table is made with the valuation). Every
//! cell cites a fact another section made — the cover states nothing of its own.

use stock_analysis::report::contract::Cause;
use stock_domain::market::MarketId;

use super::valuation::Fair;
use super::{Quote, b_id};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, cause, row, table};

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
            vec![Err(cause(
                "FOREIGN_OWNERSHIP_NOT_PRODUCED",
                "외국인 보유율 — KIS 현재가 응답 필드(N7)를 아직 싣지 않음",
            ))],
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
