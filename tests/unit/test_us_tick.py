"""us_tick — Rule 612 2단 격자 정렬·FP 결정론 테스트 (U1 분기표 = us_flow/shared/plan.md)."""
from __future__ import annotations

import math

import pytest

from stockbot.markets.us.us_tick import is_us_tick_aligned, round_to_us_tick, us_tick_size


class TestTickSize:
    @pytest.mark.parametrize(
        ("price", "tick"),
        [
            (0.0001, 0.0001),
            (0.50, 0.0001),
            (0.9999, 0.0001),
            (1.00, 0.01),     # 경계 lower-inclusive
            (150.03, 0.01),
            (700_000.0, 0.01),
        ],
    )
    def test_bands(self, price, tick):
        assert us_tick_size(price) == tick

    @pytest.mark.parametrize("bad", [0, -1.5, float("nan"), float("inf"), True, "1.0", None])
    def test_invalid_raises(self, bad):
        with pytest.raises(ValueError):
            us_tick_size(bad)


class TestRounding:
    def test_fp_representative_no_slip(self):
        # 150.03*100 = 15002.999999999998 (이진 FP) — down이 한 틱 미끄러지면 150.02가 된다.
        assert round_to_us_tick(150.03, "down") == 150.03
        assert round_to_us_tick(150.03, "up") == 150.03
        assert round_to_us_tick(150.03, "nearest") == 150.03

    @pytest.mark.parametrize(
        ("price", "direction", "expected"),
        [
            (150.034, "down", 150.03),
            (150.034, "up", 150.04),
            (150.034, "nearest", 150.03),
            (150.035, "nearest", 150.04),  # half-up
            (0.12345, "down", 0.1234),
            (0.12345, "up", 0.1235),
            (0.12345, "nearest", 0.1235),  # half-up(서브페니)
            (0.9999, "up", 0.9999),
            (0.99995, "up", 1.00),         # 경계 교차 — 양 그리드 공통 유효가
            (1.004, "down", 1.00),
        ],
    )
    def test_directions(self, price, direction, expected):
        assert round_to_us_tick(price, direction) == pytest.approx(expected, abs=1e-12)

    def test_invalid_direction(self):
        with pytest.raises(ValueError):
            round_to_us_tick(10.0, "floor")

    @pytest.mark.parametrize("bad", [0, -3.0, float("nan"), float("inf")])
    def test_invalid_price(self, bad):
        with pytest.raises(ValueError):
            round_to_us_tick(bad, "down")

    def test_idempotent_on_grid(self):
        for p in (0.0001, 0.4567, 1.00, 19.99, 150.03):
            assert round_to_us_tick(p, "down") == p
            assert round_to_us_tick(p, "up") == p


class TestAlignment:
    @pytest.mark.parametrize("price", [0.0001, 0.4567, 1.00, 1.01, 150.03, 700_000.0])
    def test_aligned(self, price):
        assert is_us_tick_aligned(price) is True

    @pytest.mark.parametrize("price", [150.034, 1.005, 0.00015])
    def test_misaligned(self, price):
        assert is_us_tick_aligned(price) is False

    def test_sub_dollar_subpenny_is_valid(self):
        # KR과 결정적 차이: $1 미만은 서브페니가 합법 격자
        assert is_us_tick_aligned(0.1234) is True
        # $1 이상은 서브페니 불법
        assert is_us_tick_aligned(1.0001) is False

    @pytest.mark.parametrize("bad", [0, -1.0, float("nan"), float("inf"), True])
    def test_invalid_false_not_raise(self, bad):
        assert is_us_tick_aligned(bad) is False

    def test_round_result_always_aligned(self):
        # 라운딩 산출은 항상 정렬 상태(왕복 불변식) — FP 잔재로 float가 미세 오차를 갖지 않는다
        for p in (0.00015, 0.7777, 1.005, 150.034, 12345.678):
            for d in ("down", "up", "nearest"):
                out = round_to_us_tick(p, d)
                assert is_us_tick_aligned(out), (p, d, out)
                assert math.isfinite(out)
