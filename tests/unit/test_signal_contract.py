"""S3 SL3 — Signal(A2) 계약 표준화 레이어 검증.

계약(flow_V2/05_S3_strategy_core/research.md §2 D3-5):
  - context_score([0,100]) → conviction([-1,+1]) 선형 재스케일(50=0 중립·새 상수 0).
  - vote-only(크기 원천 부재) → conviction=0.0 abstain.
  - as_of(date) look-ahead 계약 전파.
  - Signal 불변식: conviction ∈ [-1,1]·frozen·사이징 필드 부재(views vs positions).
"""
from __future__ import annotations

import dataclasses

import pytest
from trade.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    RankedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from trade.strategy.signal_contract import (
    CONVICTION_ABSTAIN,
    CONVICTION_MAX,
    CONVICTION_MIN,
    Signal,
    project_signal,
)

_AS_OF = "2026-07-11"


def _vote(engine_name: str, votes: list[str]) -> SpecialistVote:
    return SpecialistVote(
        engine_name=engine_name, family_scores={}, votes=votes, key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )


def _bar() -> BarData:
    return BarData(
        symbol="005930",
        trading_date=_AS_OF,
        open=100.0, high=110.0, low=95.0, close=105.0,
        volume=1000, market_cap_krw=1e12,
        avg_volume_20=900.0, atr_14=3.0, rvol=1.1,
    )


def _ranked(
    context_score: float,
    *,
    scan_strategy: str | None = None,
    entry_strategy: str | None = None,
    engine_votes: list[str] | None = None,
) -> RankedCandidate:
    scout = ScoutResult(
        symbol="005930", bar=_bar(), scout_score=50.0,
        rvol_score=50.0, level_proximity_score=50.0,
    )
    classified = ClassifiedCandidate(scout=scout, candidate_types=[])
    scored = ScoredCandidate(classified=classified, specialist_votes=[])
    return RankedCandidate(
        scored=scored, rank=1, context_score=context_score,
        intraday_potential_score=context_score, swing_context_score=context_score,
        engine_family_scores={}, engine_votes=engine_votes or [],
        key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[],
        scan_strategy=scan_strategy, entry_strategy=entry_strategy,
    )


# --- 재스케일 경계(0→-1 · 50→0 · 100→+1) ---
@pytest.mark.parametrize(
    "context_score,expected",
    [(0.0, -1.0), (25.0, -0.5), (50.0, 0.0), (75.0, 0.5), (100.0, 1.0)],
)
def test_rescale_boundaries(context_score: float, expected: float) -> None:
    sig = project_signal(_ranked(context_score), _AS_OF)
    assert sig.conviction == pytest.approx(expected)


def test_rescale_clamps_out_of_domain() -> None:
    # fail-soft 경로 방호: 도메인 밖 입력은 clamp(계약 불변식 유지).
    assert project_signal(_ranked(150.0), _AS_OF).conviction == CONVICTION_MAX
    assert project_signal(_ranked(-40.0), _AS_OF).conviction == CONVICTION_MIN


# --- abstain(vote-only, 크기 원천 부재) ---
def test_vote_only_abstains() -> None:
    vote = _vote("crr", ["RS_LEADER", "CRR_RECLAIM_CONFIRMED"])
    sig = project_signal(vote, _AS_OF)
    assert sig.conviction == CONVICTION_ABSTAIN == 0.0
    assert sig.tags == ("RS_LEADER", "CRR_RECLAIM_CONFIRMED")
    assert "abstain" in sig.thesis and "RS_LEADER" in sig.thesis
    assert sig.source == "crr"


def test_bad_type_rejected() -> None:
    with pytest.raises(TypeError):
        project_signal({"context_score": 50.0}, _AS_OF)


# --- as_of 전파(look-ahead 계약) ---
def test_as_of_propagates() -> None:
    assert project_signal(_ranked(60.0), "2026-01-02").as_of == "2026-01-02"
    assert project_signal(_vote("e", []), "2026-01-02").as_of == "2026-01-02"


def test_empty_as_of_rejected() -> None:
    with pytest.raises(ValueError, match="as_of"):
        project_signal(_ranked(60.0), "")


# --- source·tags·thesis ---
def test_source_defaults_to_scan_strategy() -> None:
    sig = project_signal(_ranked(60.0, scan_strategy="SCREENER_SWING_QUALITY"), _AS_OF)
    assert sig.source == "SCREENER_SWING_QUALITY"


def test_source_override() -> None:
    sig = project_signal(_ranked(60.0), _AS_OF, source="learn_replay")
    assert sig.source == "learn_replay"


def test_source_fallback_when_no_scan_strategy() -> None:
    assert project_signal(_ranked(60.0), _AS_OF).source == "candidate_ranker"


def test_sign_rationale_tags_surface_in_thesis() -> None:
    # 부호 근거 태그는 thesis 에 표면화(문서화)될 뿐 — 크기 가중 아님.
    sig = project_signal(
        _ranked(75.0, scan_strategy="s", entry_strategy="SUPPORT_WAIT",
                engine_votes=["RS_LEADER", "SECTOR_LEADING"]),
        _AS_OF,
    )
    assert "RS_LEADER" in sig.thesis and "SECTOR_LEADING" in sig.thesis
    assert "SUPPORT_WAIT" in sig.thesis
    assert sig.tags == ("RS_LEADER", "SECTOR_LEADING")
    # 태그가 있어도 conviction 은 context_score(75→0.5) 재스케일 단독(가중 없음).
    assert sig.conviction == pytest.approx(0.5)


def test_bearish_tags_do_not_flip_sign() -> None:
    # 부호는 context_score 재스케일이 단독 결정: 高 context_score + LAGGARD 태그여도 부호는 +.
    sig = project_signal(
        _ranked(80.0, engine_votes=["RS_LAGGARD", "SECTOR_LAGGING"]), _AS_OF,
    )
    assert sig.conviction == pytest.approx(0.6)  # (80-50)/50
    # 반대로 低 context_score → 음수(태그와 무관).
    assert project_signal(_ranked(20.0), _AS_OF).conviction == pytest.approx(-0.6)


# --- 불변식(conviction ∈ [-1,1] · frozen · sizing 필드 부재) ---
def test_conviction_within_bounds_all_scores() -> None:
    for cs in range(0, 101, 5):
        c = project_signal(_ranked(float(cs)), _AS_OF).conviction
        assert CONVICTION_MIN <= c <= CONVICTION_MAX


def test_signal_is_frozen() -> None:
    sig = project_signal(_ranked(60.0), _AS_OF)
    with pytest.raises(dataclasses.FrozenInstanceError):
        sig.conviction = 0.9  # type: ignore[misc]


def test_direct_construction_rejects_out_of_range() -> None:
    with pytest.raises(ValueError, match="conviction"):
        Signal(conviction=1.5, thesis="x", as_of=_AS_OF, source="s")
    with pytest.raises(ValueError, match="conviction"):
        Signal(conviction=-2.0, thesis="x", as_of=_AS_OF, source="s")


def test_views_not_positions_no_sizing_fields() -> None:
    # A2 계약: Signal 은 의견(view)만 — 사이징/타이밍/손절 필드는 하류 소유·계약에 부재.
    field_names = {f.name for f in dataclasses.fields(Signal)}
    forbidden = {
        "size", "quantity", "qty", "position_size", "weight", "allocation",
        "stop", "stop_loss", "sl", "target", "take_profit", "entry", "price",
        "notional", "shares",
    }
    assert field_names == {"conviction", "thesis", "as_of", "source", "tags"}
    assert not (field_names & forbidden)
