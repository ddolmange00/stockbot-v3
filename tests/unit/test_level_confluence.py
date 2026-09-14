"""Tests for support-level confluence clustering (level_confluence.py, S3).

여러 지지선이 ATR-비례 거리 내 겹치면 confluence zone. 단일 레벨(count 1)은 confluence 아님.
결정론(정렬·동률 center)·honest(빈/무효 입력)·ATR 톨러런스 경계.
"""
from __future__ import annotations

from stockbot.structure.producers.level_confluence import (
    ConfluenceParams,
    compute_level_confluence,
)


def test_empty_levels_empty_result():
    r = compute_level_confluence([], price=100.0, atr=2.0)
    assert r.zones == () and r.max_count == 0 and r.nearest_support_zone is None
    assert r.nearest_resistance_zone is None


def test_all_invalid_levels_dropped():
    r = compute_level_confluence([float("nan"), 0.0, -5.0, float("inf")], price=100.0, atr=2.0)
    assert r.zones == () and r.max_count == 0


def test_three_levels_cluster_into_one_zone():
    # 9800/9810/9820 = ATR 100의 0.5배(=50) 톨러런스 내 인접 → 한 zone(count 3)
    r = compute_level_confluence([9800.0, 9810.0, 9820.0], price=10000.0, atr=100.0)
    assert r.max_count == 3
    assert len(r.zones) == 1
    z = r.zones[0]
    assert z.lo == 9800.0 and z.hi == 9820.0 and z.count == 3
    assert abs(z.center - 9810.0) < 1e-9


def test_far_apart_levels_no_confluence():
    # 9000/9500/10000 = 톨러런스(ATR100x0.5=50) 훨씬 초과 → 각 단일 레벨 → confluence 0
    r = compute_level_confluence([9000.0, 9500.0, 10000.0], price=10000.0, atr=100.0)
    assert r.max_count == 0 and r.zones == ()


def test_two_separate_zones():
    # {9800,9820} 한 zone(2), {10500,10510} 또 한 zone(2) — 두 confluence zone
    r = compute_level_confluence(
        [9800.0, 9820.0, 10500.0, 10510.0], price=11000.0, atr=100.0
    )
    assert len(r.zones) == 2
    assert all(z.count == 2 for z in r.zones)


def test_nearest_support_zone_below_price():
    # price 10000 → 아래 zone(9800±) 선택, 위 zone(10500±)은 지지 아님
    r = compute_level_confluence(
        [9800.0, 9820.0, 10500.0, 10510.0], price=10000.0, atr=100.0
    )
    assert r.nearest_support_zone is not None
    assert r.nearest_support_zone.center < 10000.0


def test_nearest_resistance_zone_above_price():
    # A-2-6: price 10000 → 위 zone(10500±) = nearest_resistance, 아래 zone(9800±)은 저항 아님.
    r = compute_level_confluence(
        [9800.0, 9820.0, 10500.0, 10510.0], price=10000.0, atr=100.0
    )
    assert r.nearest_resistance_zone is not None
    assert r.nearest_resistance_zone.center > 10000.0
    # support와 resistance가 동시에 각각 가까운 zone을 가리킨다(대칭).
    assert r.nearest_support_zone is not None
    assert r.nearest_support_zone.center < r.nearest_resistance_zone.center


def test_no_resistance_zone_when_all_below_price():
    # 모든 confluence zone이 현재가 아래면 nearest_resistance_zone=None(돌파할 벽 없음).
    r = compute_level_confluence([9800.0, 9820.0], price=10000.0, atr=100.0)
    assert r.nearest_resistance_zone is None
    assert r.nearest_support_zone is not None


def test_resistance_zone_none_without_price():
    # price 비유한 → support/resistance nearest 모두 None(price 없이는 위/아래 판단 불가).
    r = compute_level_confluence([9800.0, 9820.0], price=float("nan"), atr=100.0)
    assert r.nearest_resistance_zone is None and r.nearest_support_zone is None
    assert r.max_count == 2  # zone 자체는 계산됨(price-agnostic)


def test_straddle_zone_excluded_from_both_sides():
    # Codex 2026-06-14 MAJOR 회귀 핀: price를 가로지르는 zone([99,101]@100, center==price)은
    # zone 전체가 한쪽에 있지 않으므로 support(hi<=price)도 resistance(lo>=price)도 아니다 →
    # 양쪽 None(이전엔 center==price라 둘 다 잡혀 측정축 오염). 99는 이미 돌파된 레벨.
    r = compute_level_confluence([99.0, 101.0], price=100.0, atr=4.0)
    assert r.max_count == 2  # zone 자체는 존재
    assert r.nearest_support_zone is None
    assert r.nearest_resistance_zone is None


def test_touch_at_price_counts_as_support():
    # 경계: hi==price인 zone은 지지(동일가 터치는 floor). [98,100]@100 → support, resistance 아님.
    r = compute_level_confluence([98.0, 100.0], price=100.0, atr=8.0)
    assert r.nearest_support_zone is not None and r.nearest_support_zone.hi == 100.0
    assert r.nearest_resistance_zone is None


def test_zero_atr_exact_dups_corroborate():
    # atr<=0 → 톨러런스 0 → 정확히 같은 값만 한 zone. dedup 제거(deep-review): 두 source가 같은
    # 9800을 emit하면 corroboration count 2(가장 강한 confluence), 9810은 별개 단일.
    r = compute_level_confluence([9800.0, 9800.0, 9810.0], price=10000.0, atr=0.0)
    assert r.max_count == 2


def test_exact_match_cross_source_corroborates():
    # deep-review 2026-06-11: dedup 제거 — 서로 다른 source가 같은 값 emit = corroboration(count↑).
    # (호출자 ranker는 source당 1개씩 dict로 넣어 same-source 반복은 구조적으로 없음.)
    r = compute_level_confluence([9800.0, 9800.0, 9800.0], price=10000.0, atr=100.0)
    assert r.max_count == 3  # 세 source가 정확히 같은 지지 → 가장 강한 confluence


def test_tolerance_param_overridable():
    # tol_mult 2.0이면 9800/10000(거리 200)이 ATR100x2=200 이내 → 한 zone
    r = compute_level_confluence(
        [9800.0, 10000.0], price=11000.0, atr=100.0,
        params=ConfluenceParams(tolerance_atr_mult=2.0),
    )
    assert r.max_count == 2


def test_deterministic_order_count_desc():
    # count 내림차순 정렬(동률 center 오름차순) — 결정론
    r = compute_level_confluence(
        [100.0, 101.0, 500.0, 501.0, 502.0], price=1000.0, atr=10.0
    )
    assert [z.count for z in r.zones] == [3, 2]  # 500-zone(3)이 먼저



def test_transitive_drift_bounded_by_tolerance():
    # deep-review 2026-06-11: 첫값 기준 → zone 폭 ≤ tol. [100,104,108,112] tol=10*0.5=5:
    # 100시작·104(폭4≤5)·108(폭8>5 새 zone)·112(폭4) → 두 zone(각 count2), 한 wide zone 아님.
    r = compute_level_confluence([100.0, 104.0, 108.0, 112.0], price=200.0, atr=10.0)
    assert r.max_count == 2
    assert len(r.zones) == 2
    for z in r.zones:
        assert z.hi - z.lo <= 5.0 + 1e-9  # 전체 폭 ≤ tol


def test_degenerate_atr_paths_conservative():
    # atr nan/inf/negative → 톨러런스 0(보수, 정확일치만). 크래시 없이 처리.
    for bad_atr in (float("nan"), float("inf"), -5.0):
        r = compute_level_confluence([9800.0, 9805.0], price=10000.0, atr=bad_atr)
        assert r.max_count == 0  # 5원 차이 < 어떤 양의 tol이면 묶일 텐데 tol=0이라 별개
