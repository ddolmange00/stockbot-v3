"""F 등록부(flow/system_flow_map.md §11) 스캔측 hardening 회귀 가드.

각 테스트는 수정 전 코드에서 실패하고 수정 후 통과한다(TDD). 전부 스캔측 순수/provider 로직 —
order-path 무접촉.
"""
from __future__ import annotations

import pytest

from stockbot.market_data.market_context.market_breadth import (
    BreadthMember,
    MarketBreadthParams,
    compute_market_breadth,
)
from stockbot.markets.kr.sources.kis_credit_provider import _parse_days
from stockbot.shared.contracts.candidate_schema import CANDIDATE_TYPE_ORDER, CANDIDATE_TYPES
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from stockbot.strategies.classify.candidate_type_classifier import classify
from stockbot.strategies.ranking.family_score_aggregator import aggregate
from stockbot.strategies.signals.route.specialist_runner import run_all_specialists


def _bar(symbol: str = "005930") -> BarData:
    return BarData(
        symbol=symbol, trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=2.0,
    )


def _classified(symbol: str = "005930") -> ClassifiedCandidate:
    scout = ScoutResult(symbol=symbol, bar=_bar(symbol), scout_score=50.0,
                        rvol_score=50.0, level_proximity_score=50.0)
    return ClassifiedCandidate(scout=scout, candidate_types=["INTRADAY_MOMENTUM"])


def _scored(votes: list[SpecialistVote]) -> ScoredCandidate:
    return ScoredCandidate(classified=_classified(), specialist_votes=votes)


# --------------------------------------------------------------------------- #
# 1. specialist 엔진 예외 격리 (F 등록부 G)
# --------------------------------------------------------------------------- #

def test_specialist_engine_exception_is_isolated(monkeypatch):
    import stockbot.strategies.signals.route.specialist_runner as sr

    def boom(_classified):
        raise ValueError("engine blew up")

    monkeypatch.setitem(sr._ENGINES, "trend_state_engine", boom)
    votes = run_all_specialists(
        ["liquidity_engine", "trend_state_engine", "regime_engine"], _classified()
    )
    # 죽은 엔진은 error vote로 대체되고 나머지 결과는 보존(전체 스캔 사망 아님).
    assert len(votes) == 3
    names = [v.engine_name for v in votes]
    assert names == ["liquidity_engine", "trend_state_engine", "regime_engine"]
    err = votes[1]
    assert err.votes == ["ENGINE_ERROR:trend_state_engine"]
    assert err.family_scores == {}  # 날조 없음(랭킹/측정 무영향)
    assert "LIQUIDITY_ASSESSED" in votes[0].votes


# --------------------------------------------------------------------------- #
# 2. family_score None skip + clamp (F 등록부 H/J)
# --------------------------------------------------------------------------- #

def test_family_score_none_does_not_crash_and_is_skipped():
    vote = SpecialistVote(
        engine_name="x", family_scores={"trend": None, "volume": 40.0}, votes=[],
        key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    fs = aggregate(_scored([vote]))
    assert fs.trend == 0.0    # None skip (no crash, no fabrication)
    assert fs.volume == 40.0


def test_family_score_out_of_range_is_clamped():
    vote = SpecialistVote(
        engine_name="x", family_scores={"volume": 250.0, "trend": -30.0}, votes=[],
        key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    fs = aggregate(_scored([vote]))
    assert fs.volume == 100.0   # clamp high
    assert fs.trend == 0.0      # clamp low


def test_family_score_risk_invert_clamped():
    # risk raw 250 → invert 100-250=-150 → clamp 0
    vote = SpecialistVote(
        engine_name="x", family_scores={"risk": 250.0}, votes=[],
        key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    fs = aggregate(_scored([vote]))
    assert 0.0 <= fs.risk <= 100.0
    assert fs.risk == 0.0


# --------------------------------------------------------------------------- #
# 6. candidate_types 선언 순위 정렬 (F 등록부 F13-c)
# --------------------------------------------------------------------------- #

def test_candidate_type_order_covers_all_types():
    assert frozenset(CANDIDATE_TYPE_ORDER) == CANDIDATE_TYPES


def test_candidate_types_sorted_by_declared_priority():
    # rvol=6 (event) + gap + near-prior-high(swing breakout) → 다중 타입. primary = 선언 우선순위.
    scout = ScoutResult(
        symbol="005930",
        bar=BarData(
            symbol="005930", trading_date="2026-06-01", open=77000.0, high=78000.0,
            low=74000.0, close=75500.0, volume=2_000_000, market_cap_krw=5e14,
            avg_volume_20=1_000_000.0, atr_14=1000.0, rvol=6.0,
            prior_high=75800.0, prior_low=74500.0,
        ),
        scout_score=60.0, rvol_score=60.0, level_proximity_score=30.0,
    )
    types = classify(scout).candidate_types
    # 순서가 CANDIDATE_TYPE_ORDER의 부분수열이어야 한다(코드순 우연 아님).
    ranks = [CANDIDATE_TYPE_ORDER.index(t) for t in types]
    assert ranks == sorted(ranks), types
    # EVENT_DRIVEN 은 존재하지만 더 이상 [0] 이 아니다(코드순에선 [0]이었음).
    assert "EVENT_DRIVEN" in types
    assert types[0] != "EVENT_DRIVEN"


# --------------------------------------------------------------------------- #
# 8. premarket/flat breadth 세션 가드 (F 등록부 F13-g)
# --------------------------------------------------------------------------- #

def _members_all_unchanged(n: int) -> list[BreadthMember]:
    return [
        BreadthMember(symbol=f"{i:06d}", open=100.0, close=100.0, market_cap_krw=1e11)
        for i in range(n)
    ]


def test_breadth_all_unchanged_is_unmeasurable_not_weak():
    p = MarketBreadthParams()
    snap = compute_market_breadth(_members_all_unchanged(p.min_members + 5), p)
    assert snap is None  # 장전/flat = None(spurious WEAK 아님)


def test_breadth_real_session_still_computes():
    p = MarketBreadthParams()
    members = [
        BreadthMember(symbol=f"{i:06d}", open=100.0, close=101.0 if i % 2 else 99.0,
                      market_cap_krw=1e11)
        for i in range(p.min_members + 5)
    ]
    snap = compute_market_breadth(members, p)
    assert snap is not None  # 실제 세션 움직임 = 정상 산출


# --------------------------------------------------------------------------- #
# 10. credit balance date-cap (F 등록부 D)
# --------------------------------------------------------------------------- #

def _credit_payload(dates_newest_first: list[str]) -> dict:
    # KIS output = most-recent-first (probe-verified); _parse_days reverses to ascending.
    # magnitude = 융자 잔고 주식수(whol_loan_rmnd_stcn) — 2026-08-02 재probe 로 gvrt 가 공여율
    # 임이 확정돼 잔고 필드로 교체됐다(kis_credit_provider 모듈 docstring 검산 참조).
    return {
        "output": [
            {"deal_date": d, "whol_loan_rmnd_stcn": "1000"} for d in dates_newest_first
        ]
    }


def test_credit_future_dated_rows_dropped_on_replay():
    # replay: trading_date 과거 → 그보다 미래 날짜 행은 drop(look-ahead 차단), 나머지는 유지
    payload = _credit_payload(["20260605", "20260602", "20260601"])
    days = _parse_days(payload, "2026-06-02")
    assert days is not None
    dates = [d.date for d in days]
    assert "20260605" not in dates                       # 미래 행 제거
    assert dates == ["20260601", "20260602"]             # 나머지 ascending


def test_credit_live_today_row_kept():
    # live: trading_date == today → 오늘 행은 == 통과, 전부 유지
    payload = _credit_payload(["20260603", "20260602", "20260601"])
    days = _parse_days(payload, "2026-06-03")
    assert days is not None
    assert [d.date for d in days] == ["20260601", "20260602", "20260603"]  # ascending, 무손실


def test_credit_malformed_trading_date_disables_cap():
    payload = _credit_payload(["20260602", "20260601"])
    days = _parse_days(payload, "")  # cap 미적용(빈 문자열 = 미래 비교 불가)
    assert days is not None and len(days) == 2


if __name__ == "__main__":  # pragma: no cover
    pytest.main([__file__, "-q"])
