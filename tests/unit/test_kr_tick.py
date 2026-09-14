"""KRX 호가가격단위 유틸 — 검증된 post-2023-01-25 표(보통주, KOSPI=KOSDAQ=NXT 일원화)."""
from __future__ import annotations

import pytest

from stockbot.markets.kr.kr_tick import (
    is_kr_tick_aligned,
    kr_tick_size,
    round_to_kr_tick,
)

# --------------------------------------------------------------------------- #
# kr_tick_size — 밴드 + 경계(lower-inclusive)
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("price,tick", [
    (1, 1), (999, 1), (1_999, 1),                 # < 2,000 → 1
    (2_000, 5), (3_000, 5), (4_999, 5),           # 2,000~ < 5,000 → 5
    (5_000, 10), (9_999, 10), (19_999, 10),       # 5,000~ < 20,000 → 10
    (20_000, 50), (35_000, 50), (49_999, 50),     # 20,000~ < 50,000 → 50
    (50_000, 100), (70_000, 100), (199_999, 100), # 50,000~ < 200,000 → 100
    (200_000, 500), (499_999, 500),               # 200,000~ < 500,000 → 500
    (500_000, 1_000), (1_000_000, 1_000),         # >= 500,000 → 1,000
])
def test_tick_size_bands_and_boundaries(price, tick):
    assert kr_tick_size(price) == tick


def test_tick_size_boundary_is_lower_inclusive():
    # 경계값은 상위 밴드 tick(예: 정확히 2,000 → 5, 직전 1,999 → 1).
    assert kr_tick_size(1_999) == 1 and kr_tick_size(2_000) == 5
    assert kr_tick_size(19_999) == 10 and kr_tick_size(20_000) == 50
    assert kr_tick_size(199_999) == 100 and kr_tick_size(200_000) == 500
    assert kr_tick_size(499_999) == 500 and kr_tick_size(500_000) == 1_000


@pytest.mark.parametrize("bad", [0, -1, -100.0, float("nan"), float("inf"), True])
def test_tick_size_rejects_non_positive_or_non_finite(bad):
    with pytest.raises(ValueError):
        kr_tick_size(bad)


# --------------------------------------------------------------------------- #
# round_to_kr_tick — down/up/nearest
# --------------------------------------------------------------------------- #

def test_round_down_for_buy_limit():
    # 70,005원(tick 100) 매수 LIMIT → 내림 70,000(원하는 매수가 초과 금지). Codex 예시.
    assert round_to_kr_tick(70_005, "down") == 70_000
    assert round_to_kr_tick(4_999, "down") == 4_995    # tick 5
    assert round_to_kr_tick(19_997, "down") == 19_990  # tick 10


def test_round_up_for_sell_limit():
    assert round_to_kr_tick(70_005, "up") == 70_100    # tick 100
    assert round_to_kr_tick(4_991, "up") == 4_995      # tick 5


def test_round_nearest_half_up():
    assert round_to_kr_tick(70_049, "nearest") == 70_000   # < 70,050 → 70,000
    assert round_to_kr_tick(70_050, "nearest") == 70_100   # 정확히 중간 → half-up
    assert round_to_kr_tick(70_051, "nearest") == 70_100


def test_already_aligned_price_unchanged():
    for p in (1_999, 2_000, 5_000, 20_000, 50_000, 70_000, 200_000, 500_000):
        assert round_to_kr_tick(p, "down") == p
        assert round_to_kr_tick(p, "up") == p
        assert round_to_kr_tick(p, "nearest") == p


def test_boundary_crossing_via_rounding_is_valid():
    # 19,998(tick 10) 올림 → 20,000(상위 밴드 시작·tick 50의 배수이기도 함 = 유효가).
    up = round_to_kr_tick(19_998, "up")
    assert up == 20_000 and is_kr_tick_aligned(up)
    # 4,999(tick 5) 올림 → 5,000(tick 10 밴드 시작·유효).
    up2 = round_to_kr_tick(4_999, "up")
    assert up2 == 5_000 and is_kr_tick_aligned(up2)


def test_result_is_int():
    assert isinstance(round_to_kr_tick(70_005.7, "down"), int)


def test_round_rejects_bad_direction():
    with pytest.raises(ValueError):
        round_to_kr_tick(10_000, "sideways")


@pytest.mark.parametrize("bad", [0, -5, float("nan"), float("inf")])
def test_round_rejects_invalid_price(bad):
    with pytest.raises(ValueError):
        round_to_kr_tick(bad, "down")


# --------------------------------------------------------------------------- #
# is_kr_tick_aligned
# --------------------------------------------------------------------------- #

def test_is_aligned():
    assert is_kr_tick_aligned(70_000)        # tick 100 배수
    assert is_kr_tick_aligned(19_990)        # tick 10 배수
    assert not is_kr_tick_aligned(70_005)    # tick 100 비배수
    assert not is_kr_tick_aligned(70_000.5)  # 비정수
    assert not is_kr_tick_aligned(0)         # 비양수
    assert not is_kr_tick_aligned(float("inf"))


def test_round_then_aligned_invariant():
    # 라운딩 결과는 항상 정렬됨(전 방향·여러 가격대).
    for p in (1_234, 3_333, 7_777, 23_456, 88_888, 234_567, 777_777):
        for d in ("down", "up", "nearest"):
            assert is_kr_tick_aligned(round_to_kr_tick(p, d))
