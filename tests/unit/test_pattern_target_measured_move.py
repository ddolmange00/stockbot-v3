"""L-4 차트패턴 measured-move 목표가(pattern_target) 테스트.

검증: ①pure helper `_measured_move_target` 분기 테이블(정상·height<=0·non-finite·돌파점<=0)
②어댑터 통합 — DETECTED 패턴이 **네임스페이스 키** ``pattern_target`` 로 목표를 방출 + 값이 공식과
일치(돌파점+패턴폭)·목표 > 돌파점 ③**검수 F1 재발 방지 가드(trade-inert 격리)**: pattern_target 이
plain "support"/"resistance" 무접촉 + 병합 후 kl.support/resistance 불변 + ranker min 병합 방향 +
plain 방향/confluence 집합 비합류 ④스키마 라운드트립(finite>0·하위호환).
"""
from __future__ import annotations

import copy
import math

import pytest

from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateSchemaError,
    KeyLevels,
    parse_candidate_file,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoutResult,
)
from stockbot.strategies.ranking.candidate_ranker import (
    _LEVEL_MAX_KEYS,
    _LEVEL_MIN_KEYS,
    _PATTERN_TARGET_MIN_KEYS,
    _RESISTANCE_CONFLUENCE_KEYS,
    _merge_level,
)
from stockbot.strategies.signals.route.specialist_runner import run_specialist
from stockbot.strategies.signals.specialists.adapters._helpers import (
    PATTERN_TARGET_KEY,
    _measured_move_target,
)

_PATTERN_TARGET = "pattern_target"


# --------------------------------------------------------------------------- #
# ① pure helper — measured-move 분기 테이블
# --------------------------------------------------------------------------- #
def test_measured_move_normal():
    # 돌파점 100 + 폭 20 = 120 (> 돌파점, 항상)
    assert _measured_move_target(100.0, 20.0) == 120.0


def test_measured_move_always_above_breakout():
    # height>0 이면 target 은 항상 돌파점보다 크다("목표 <= 돌파점 무방출" 규율 자동 충족)
    for bp, h in ((50.0, 0.1), (12345.0, 1.0), (1.0, 1000.0)):
        t = _measured_move_target(bp, h)
        assert t is not None and t > bp


def test_measured_move_zero_or_negative_height_none():
    assert _measured_move_target(100.0, 0.0) is None
    assert _measured_move_target(100.0, -5.0) is None


def test_measured_move_nonfinite_none():
    assert _measured_move_target(100.0, math.nan) is None
    assert _measured_move_target(100.0, math.inf) is None
    assert _measured_move_target(math.nan, 20.0) is None
    assert _measured_move_target(math.inf, 20.0) is None


def test_measured_move_nonpositive_breakout_none():
    assert _measured_move_target(0.0, 20.0) is None
    assert _measured_move_target(-100.0, 20.0) is None


def test_pattern_target_key_constant():
    # 어댑터/스키마/ranker 가 같은 문자열을 쓰는지 SSOT 핀(원칙 A)
    assert PATTERN_TARGET_KEY == _PATTERN_TARGET


# --------------------------------------------------------------------------- #
# ② 어댑터 통합 — rectangle DETECTED → 네임스페이스 pattern_target 방출
# --------------------------------------------------------------------------- #
def _bardata() -> BarData:
    return BarData(
        symbol="X", trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _classified(history: tuple[DailyBar, ...] | None) -> ClassifiedCandidate:
    scout = ScoutResult(symbol="X", bar=_bardata(), scout_score=50.0, rvol_score=50.0,
                        level_proximity_score=50.0)
    return ClassifiedCandidate(
        scout=scout, candidate_types=["SWING_BREAKOUT"], completed_daily_history=history,
    )


def _seg(bars: list[DailyBar], c0: float, c1: float, n: int, rng: float = 0.004) -> None:
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(DailyBar(f"2024{(len(bars) % 12) + 1:02d}{(len(bars) % 28) + 1:02d}", o, hi, lo, c, 1000.0))


def _rectangle_history(box_lo: float = 90.0, box_hi: float = 100.0,
                       breakout_to: float = 105.0, leg: int = 6) -> tuple[DailyBar, ...]:
    """test_rectangle_breakout_specialist._build 동형 — 확정 DETECTED 박스 돌파."""
    b: list[DailyBar] = []
    _seg(b, 50.0, box_lo, 60)
    for _ in range(3):
        _seg(b, box_lo, box_hi, leg)
        _seg(b, box_hi, box_lo, leg)
    _seg(b, box_lo, breakout_to, 4)
    return tuple(b)


def test_rectangle_emits_namespaced_pattern_target():
    vote = run_specialist("rectangle_breakout_engine", _classified(_rectangle_history()))
    assert "RECTANGLE_DETECTED" in vote.votes, vote.votes
    kl = vote.key_levels
    assert _PATTERN_TARGET in kl, kl
    # 공식: 돌파(box_top) + 박스 높이(box_top - box_bottom)
    box_top = kl["resistance"]
    box_bottom = kl["support"]
    expected = box_top + (box_top - box_bottom)
    assert kl[_PATTERN_TARGET] == pytest.approx(expected)
    assert kl[_PATTERN_TARGET] > box_top          # 항상 돌파점 위


def test_no_pattern_target_without_history():
    vote = run_specialist("rectangle_breakout_engine", _classified(None))
    assert _PATTERN_TARGET not in vote.key_levels
    assert vote.key_levels == {}


def _cup_history(*, last_high_mult: float = 1.0) -> tuple[DailyBar, ...]:
    """test_cup_handle_specialist._build 동형(warmup→left rim→cup→handle→drift) DailyBar 판.

    ``last_high_mult`` > 1 이면 마지막 봉 high 를 우측 rim 위로 올린다 — detector 의
    right_search 가 마지막 봉을 제외(base[cup_low_idx+1 : n-1], cup_handle.py:151)하므로
    pivot_price(= max(right_rim, handle highs)) > right_rim 케이스를 만든다."""
    b: list[DailyBar] = []

    def seg(c0: float, c1: float, n: int, rng: float = 0.004) -> None:
        for i in range(1, n + 1):
            c = c0 + (c1 - c0) * i / n
            o = b[-1].close if b else c
            hi = max(o, c) * (1 + rng)
            lo = min(o, c) * (1 - rng)
            b.append(DailyBar(f"d{len(b)}", o, hi, lo, c, 1000.0))

    seg(50, 85, 60)        # MA warm-up (outside base_window)
    seg(85, 100.0, 25)     # rise into the left rim
    seg(100.0, 76.0, 45)   # cup down
    seg(76.0, 100.0, 45)   # cup up (right rim)
    seg(100.0, 95.0, 10)   # handle pullback
    seg(95.0, 98.0, 5)     # drift toward pivot
    if last_high_mult > 1.0:
        last = b[-1]
        b[-1] = DailyBar(last.date, last.open, last.high * last_high_mult,
                         last.low, last.close, last.volume)
    return tuple(b)


def test_cup_handle_depth_uses_pivot_not_rim():
    """검수 MINOR-1: pivot > right_rim(핸들 high 가 rim 위) 케이스에서 컵 깊이 base = pivot_price.

    target = pivot + (pivot - cup_low) — right_rim 혼합참조였다면 pivot + (right_rim - cup_low)
    로 더 작았을 것(두 base 가 실제로 갈리는 픽스처로 핀)."""
    from stockbot.strategies.signals.specialists.cup_handle import detect_cup_handle

    hist = _cup_history(last_high_mult=1.03)   # 마지막 봉 high ≈ rim 위 → pivot lifts
    r = detect_cup_handle(hist)
    assert r is not None and r.is_cup_handle, f"reasons={getattr(r, 'reasons', None)}"
    assert r.pivot_price > r.right_rim         # 픽스처 전제: 두 base 가 실제로 갈린다

    vote = run_specialist("cup_handle_engine", _classified(hist))
    assert "CUP_HANDLE_DETECTED" in vote.votes
    expected = r.pivot_price + (r.pivot_price - r.cup_low)
    assert vote.key_levels[_PATTERN_TARGET] == pytest.approx(expected)
    # 혼합참조(right_rim 깊이)와 다른 값임을 명시 핀
    mixed = r.pivot_price + (r.right_rim - r.cup_low)
    assert vote.key_levels[_PATTERN_TARGET] != pytest.approx(mixed)


# --------------------------------------------------------------------------- #
# ③ 검수 F1 재발 방지 가드 — trade-inert 격리
# --------------------------------------------------------------------------- #
def test_pattern_target_isolated_from_plain_sets():
    """pattern_target 은 plain 방향 집합·confluence 집합과 절대 혼합 금지(F1 격리 핀).

    plain 집합에 합류하면 kl.support/resistance·support_zone_*/resistance_zone_* 가 변해
    level_respect activation arming·support_break veto·confluence zone 이 침묵 변경(trade-inert 위반).
    """
    assert _PATTERN_TARGET not in _LEVEL_MIN_KEYS
    assert _PATTERN_TARGET not in _LEVEL_MAX_KEYS
    assert _PATTERN_TARGET not in _RESISTANCE_CONFLUENCE_KEYS
    # 방향 등재는 전용 집합에서만(min 병합)
    assert frozenset({_PATTERN_TARGET}) == _PATTERN_TARGET_MIN_KEYS


def test_pattern_target_merge_is_min():
    """여러 패턴 동시 발화 → min 병합(현재가 위 최근접 목표 = 보수). 인자 순서 무관 결정론."""
    levels: dict[str, float] = {}
    _merge_level(levels, _PATTERN_TARGET, 12000.0)
    _merge_level(levels, _PATTERN_TARGET, 11000.0)   # 더 가까운 목표
    _merge_level(levels, _PATTERN_TARGET, 13000.0)
    assert levels[_PATTERN_TARGET] == 11000.0
    # 역순으로도 동일(결정론)
    rev: dict[str, float] = {}
    for v in (13000.0, 11000.0, 12000.0):
        _merge_level(rev, _PATTERN_TARGET, v)
    assert rev[_PATTERN_TARGET] == 11000.0


def test_merged_plain_levels_unchanged_by_pattern_target():
    """병합 dict 에 pattern_target 을 실어도 plain support/resistance 는 before/after 동일."""
    base: dict[str, float] = {}
    _merge_level(base, "support", 11000.0)
    _merge_level(base, "resistance", 12000.0)
    with_target = dict(base)
    _merge_level(with_target, _PATTERN_TARGET, 13500.0)
    assert with_target["support"] == base["support"]
    assert with_target["resistance"] == base["resistance"]
    assert with_target[_PATTERN_TARGET] == 13500.0


def test_pattern_target_never_plain_key():
    """어댑터가 pattern_target 을 plain "support"/"resistance" 로 절대 내지 않는다(F1 재발 방지).

    rectangle DETECTED vote 의 pattern_target 은 전용 키로만 실리고 plain 키에 새어들지 않는다.
    """
    vote = run_specialist("rectangle_breakout_engine", _classified(_rectangle_history()))
    # pattern_target 값이 실수로 plain 키에 복사되지 않았는지 — 값이 다르므로 키로 확인
    assert vote.key_levels.get("resistance") != vote.key_levels.get(_PATTERN_TARGET)


# --------------------------------------------------------------------------- #
# ④ 스키마 라운드트립 (finite>0 · 하위호환)
# --------------------------------------------------------------------------- #
def test_keylevels_pattern_target_default_none():
    assert KeyLevels().pattern_target is None


# candidate_schema 테스트와 동형 유효 파일 템플릿(shared/candidates 미접촉·self-contained).
_SAMPLE: dict = {
    "schema_version": SCHEMA_VERSION,
    "trading_date": "2026-05-29",
    "market": "US",
    "scan_mode": "PREMARKET",
    "created_at_utc": "2026-05-29T08:30:00+00:00",
    "expires_at": "2026-05-29T20:00:00+00:00",
    "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
    "candidates": [
        {
            "symbol": "NVDA", "rank": 1, "context_score": 82.5,
            "intraday_potential_score": 78.0, "swing_context_score": 60.0,
            "candidate_types": ["SWING_BREAKOUT"],
            "engine_family_scores": {
                "liquidity": 90.0, "volume": 85.0, "trend": 70.0, "level": 75.0,
                "event": 40.0, "regime": 65.0, "risk": 20.0, "playbook": 80.0,
            },
            "allowed_playbooks": ["SWING_BREAKOUT"],
            "key_levels": {"prior_high": 128.4, "support": 121.0, "resistance": 130.0},
            "activation_required": ["rvol_confirm"],
            "risk_flags": [], "engine_votes": [],
        }
    ],
}


def _file_with_target(value) -> dict:
    raw = copy.deepcopy(_SAMPLE)
    raw["candidates"][0]["key_levels"]["pattern_target"] = value
    return raw


def test_schema_parses_pattern_target():
    cf = parse_candidate_file(_file_with_target(13500.0))
    kl = cf.candidates[0].key_levels
    assert kl.pattern_target == 13500.0
    # 라운드트립: to_dict → 재파싱 동일
    kl2 = parse_candidate_file(cf.to_dict()).candidates[0].key_levels
    assert kl2.pattern_target == 13500.0


def test_schema_pattern_target_absent_is_none_byte_identical():
    cf = parse_candidate_file(copy.deepcopy(_SAMPLE))
    assert cf.candidates[0].key_levels.pattern_target is None
    out = cf.to_dict()["candidates"][0]["key_levels"]
    assert "pattern_target" not in out          # 부재 → 미출현(구파일 byte-동일)


def test_schema_rejects_nonpositive_pattern_target():
    with pytest.raises(CandidateSchemaError):
        parse_candidate_file(_file_with_target(0.0))
    with pytest.raises(CandidateSchemaError):
        parse_candidate_file(_file_with_target(-1.0))
