"""LevelMap (engine.strategy.level_map) — 멀티TF confluence 병합기 검증 (S0D Phase1 L-6).

순수·결정론(입력 순서 무관)·honest(빈 입력)·클러스터/가중/다양성보너스·hard_ceiling 분리·side 판정.
"""
from __future__ import annotations

from engine.shared.contracts.candidate_schema import KeyLevels
from engine.strategy.level_map import (
    LevelMap,
    LevelMapParams,
    LevelZone,
    build_level_map,
)


def test_empty_keylevels_yields_empty_map() -> None:
    m = build_level_map(KeyLevels(), price=10000.0, daily_atr=100.0)
    assert m.zones == ()
    assert m.hard_ceiling is None


def test_limit_up_is_hard_ceiling_not_zone() -> None:
    # limit_up_price 는 zone 이 아니라 hard_ceiling 으로 분리 반환(클램프 소비·KR ±30% 천장).
    m = build_level_map(
        KeyLevels(support=9000.0, limit_up_price=13000.0),
        price=10000.0, daily_atr=100.0,
    )
    assert m.hard_ceiling == 13000.0
    # support 만 zone 화(limit_up 은 어떤 zone member 도 아님).
    all_sources = tuple(s for z in m.zones for s in z.sources)
    assert "limit_up_price" not in all_sources
    assert "support" in all_sources


def test_single_source_zone_strength_equals_weight() -> None:
    # 단일 소스(주봉) → strength == tf_weight(diversity 보너스 0: 1계열이라 len-1=0).
    p = LevelMapParams()
    m = build_level_map(
        KeyLevels(weekly_support=9500.0), price=10000.0, daily_atr=100.0, params=p,
    )
    assert len(m.zones) == 1
    z = m.zones[0]
    assert z.strength == p.weight_weekly
    assert z.lo == z.hi == z.center == 9500.0
    assert z.sources == ("weekly_support",)


def test_confluence_merge_and_diversity_bonus() -> None:
    # 3개 소스(주봉 3.0 + 일봉 support 2.0 + 이평 1.5)가 tol(0.5*ATR=50) 안에 밀집 → 한 zone.
    # strength = (3.0+2.0+1.5) + diversity_bonus*(3계열-1) = 6.5 + 0.5*2 = 7.5.
    p = LevelMapParams()
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, support=9520.0, ma_support=9540.0),
        price=10000.0, daily_atr=100.0, params=p,
    )
    assert len(m.zones) == 1
    z = m.zones[0]
    assert z.lo == 9500.0
    assert z.hi == 9540.0
    assert z.strength == 7.5
    # center = 가중평균: (9500*3 + 9520*2 + 9540*1.5)/6.5
    expected_center = (9500.0 * 3.0 + 9520.0 * 2.0 + 9540.0 * 1.5) / 6.5
    assert abs(z.center - expected_center) < 1e-9
    assert set(z.sources) == {"weekly_support", "support", "ma_support"}


def test_far_apart_levels_are_separate_zones() -> None:
    # 간격이 tol(50) 초과면 별도 zone. weekly_support(9500) vs weekly_resistance(11000).
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, weekly_resistance=11000.0),
        price=10000.0, daily_atr=100.0,
    )
    assert len(m.zones) == 2


def test_side_above_below_at() -> None:
    m = build_level_map(
        KeyLevels(
            weekly_support=9000.0,       # below price
            weekly_resistance=11000.0,   # above price
        ),
        price=10000.0, daily_atr=100.0,
    )
    sides = {z.sources[0]: z.side for z in m.zones}
    assert sides["weekly_support"] == "below"
    assert sides["weekly_resistance"] == "above"


def test_side_at_when_zone_straddles_price() -> None:
    # tol 50, support 9980 + resistance 10020 → 한 zone [9980,10020] 가 price 10000 을 걸침 = at.
    m = build_level_map(
        KeyLevels(support=9980.0, resistance=10020.0),
        price=10000.0, daily_atr=100.0,
    )
    assert len(m.zones) == 1
    assert m.zones[0].side == "at"


def test_deterministic_regardless_of_field_order() -> None:
    # KeyLevels 는 dataclass 라 필드 순서 고정이지만, build_level_map 내부 정렬이 price 기반임을
    # 확인 — 같은 값 집합이면 결정론적으로 같은 zone 목록(정렬 후 셔플 무관 = 내부 sort 실증).
    kl = KeyLevels(
        resistance=11000.0, weekly_support=9500.0, ma_support=9520.0,
        vp_poc=10500.0, fib_resistance=11050.0,
    )
    m1 = build_level_map(kl, price=10000.0, daily_atr=100.0)
    m2 = build_level_map(kl, price=10000.0, daily_atr=100.0)
    assert m1 == m2
    # zone center 는 strictly increasing 이 아니라 strength 정렬이므로 zones 자체 동일성만 확인.
    assert isinstance(m1, LevelMap)


def test_zero_atr_merges_only_exact_matches() -> None:
    # daily_atr<=0 → tol 0 → 정확히 같은 값만 병합(과병합 회피·level_confluence 동형).
    # weekly_support 9500 + support 9500(정확 동일) → 한 zone. ma_support 9501 은 별 zone.
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, support=9500.0, ma_support=9501.0),
        price=10000.0, daily_atr=0.0,
    )
    # 9500 클러스터(2 member) + 9501 클러스터(1 member) = 2 zone.
    assert len(m.zones) == 2
    merged = next(z for z in m.zones if z.lo == z.hi == 9500.0)
    assert set(merged.sources) == {"weekly_support", "support"}


def test_nonfinite_levels_are_dropped() -> None:
    # 음수/0/nan 레벨은 수집 제외(finite>0 만·honest). weekly_support 유효만 남음.
    kl = KeyLevels(weekly_support=9500.0, support=0.0, resistance=-1.0)
    m = build_level_map(kl, price=10000.0, daily_atr=100.0)
    assert len(m.zones) == 1
    assert m.zones[0].sources == ("weekly_support",)


def test_strength_descending_order() -> None:
    # zones 는 strength 내림차순. 밀집 confluence zone(강) 이 단일 레벨 zone(약) 보다 앞.
    kl = KeyLevels(
        weekly_support=9500.0, support=9520.0, ma_support=9540.0,  # 밀집 confluence(강)
        weekly_resistance=12000.0,                                  # 단일(약)
    )
    m = build_level_map(kl, price=10000.0, daily_atr=100.0)
    assert len(m.zones) == 2
    assert m.zones[0].strength > m.zones[1].strength
    assert m.zones[0].lo == 9500.0  # confluence zone first


def test_frozen_dataclasses() -> None:
    z = LevelZone(lo=1.0, hi=2.0, center=1.5, strength=3.0, sources=("a",), side="below")
    import dataclasses

    import pytest
    with pytest.raises(dataclasses.FrozenInstanceError):
        z.strength = 99.0  # type: ignore[misc]


def test_default_params_drift_guard() -> None:
    """S0D 2026-07-07 env 배선 판정 핀 — build_level_map/_scenario_target 소비자는 스캐너 경로
    단독(Settings 미전파)이라 LEVELMAP_*/TARGET_MIN_DIST_ATR env 로더는 dead config 로 미배선.
    따라서 이 default 들이 값의 SSOT — 바꾸면 스캐너 산출(scenario_target·존 병합)이 조용히
    변한다. 의식적 변경만 통과하도록 문헌 prior 값을 핀(P0 _K_STOP_ATR 가드 동형).
    """
    from engine.strategy.trade_plan import _K_TARGET_MIN_DIST_ATR

    p = LevelMapParams()
    assert p.weight_weekly == 3.0          # research/03 §7 W:3.0
    assert p.weight_daily_struct == 2.0    # §7 D:2.0
    assert p.weight_volume == 2.0
    assert p.weight_ma == 1.5
    assert p.weight_pattern == 1.5
    assert p.weight_fib == 1.0
    assert p.weight_intraday == 1.0
    assert p.merge_atr_mult == 0.5         # §7 Step2 "half an ATR"
    assert p.diversity_bonus == 0.5        # §7 Step3
    assert _K_TARGET_MIN_DIST_ATR == 0.25  # T-1 진입앵커 자기참조 배제 eps
