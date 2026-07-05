"""결정핵 SSOT 슬라이스 1 (flow/07 §R3) — 동결 클로저 EQUAL 게이트.

양측(shadow observe / order_loop / RiskEngine)이 각자 손으로 들고 있던 판정식·계산식을
``engine.risk.portfolio_gates`` 순수함수로 흡수하기 前 상태를 **verbatim 동결**해, seeded 그리드
(경계 0/음수/inf/nan 포함)에서 ``old_shadow == old_live == new_common`` 3자 동등을 기계증명한다.
byte-identical = 거동 무변경 슬라이스. 동결부가 서로 다르면(=이미 발산) 이 테스트가 STOP 신호.
"""
from __future__ import annotations

import math

import pytest

from engine.risk import portfolio_gates as pg

# ── seeded 경계 그리드 ────────────────────────────────────────────────────────
_INF = math.inf
_NAN = math.nan
_SCALARS = [-1000.0, -12.34, -1.0, -0.001, 0.0, 0.001, 1.0, 5.0, 12.34, 100.0, 1000.0, _INF, -_INF, _NAN]
_LIMITS = [0.0, 0.5, 1.0, 2.5, 5.0, 12.34, 100.0]
_COUNTS = [0, 1, 4, 5, 6, 100]
_PRICES = [None, -50.0, -0.001, 0.0, 0.001, 1.0, 72000.0, _INF, -_INF, _NAN]
_ENTRIES = [0.001, 1.0, 100.0, 72000.0]
_QTYS = [0, 1, 10, 1000]
_STOPS = [0.0, 1.0, 69500.0, 100000.0]
_PSR = [0.001, 1.0, 2500.0]
_PROX = [0.001, 0.5, 1.0, 2.5]


def _eq(a: float, b: float) -> bool:
    """nan-aware float 동등(byte 수준: 둘 다 nan 이면 동등)."""
    if isinstance(a, float) and isinstance(b, float) and math.isnan(a) and math.isnan(b):
        return True
    return a == b


# ── 동결 클로저: 양측 구식 verbatim ──────────────────────────────────────────
def _frozen_shadow_daily(pnl_pct: float, limit: float) -> bool:
    # shadow._entry_risk_gate_blocked: `daily_pnl_pct <= -self._daily_loss_limit_pct`
    return pnl_pct <= -limit


def _frozen_live_daily(pnl_pct: float, limit: float) -> bool:
    # risk_engine._chk_daily_loss_limit / order_loop._compute_mtm: `pnl_pct <= -limit`
    return pnl_pct <= -limit


def _frozen_shadow_dd(dd_pct: float, limit: float) -> bool:
    # shadow: `dd_pct >= self._cumulative_drawdown_limit_pct`
    return dd_pct >= limit


def _frozen_live_dd(dd_pct: float, limit: float) -> bool:
    # risk_engine._chk_cumulative_drawdown: `p.cumulative_drawdown_pct >= limit`
    return dd_pct >= limit


def _frozen_shadow_gross(projected_pct: float, max_pct: float) -> bool:
    # shadow: `projected_pct > self._max_gross_exposure_pct`
    return projected_pct > max_pct


def _frozen_live_gross(projected_pct: float, max_pct: float) -> bool:
    # risk_engine._chk_gross_exposure: `projected_pct > self._p.max_gross_exposure_pct`
    return projected_pct > max_pct


def _frozen_shadow_heat(projected_pct: float, limit: float) -> bool:
    # shadow: `heat_pct >= self._portfolio_heat_limit_pct`
    return projected_pct >= limit


def _frozen_live_heat(projected_pct: float, limit: float) -> bool:
    # risk_engine._chk_portfolio_heat: `projected_pct >= self._p.portfolio_heat_limit_pct`
    return projected_pct >= limit


def _frozen_shadow_maxpos(count: int, limit: int) -> bool:
    # shadow.consider_entry: `self._committed() >= self._max_positions`
    return count >= limit


def _frozen_live_maxpos(count: int, limit: int) -> bool:
    # risk_engine._chk_max_positions: `len(p.open_symbols) >= self._p.max_positions`
    return count >= limit


def _frozen_shadow_mark(marks) -> float:
    # shadow._unrealized_mark_krw 합산부: skip None/non-finite, sum (last - entry)*qty_open
    unrealized = 0.0
    for price, entry, qty_open in marks:
        if price is None or not math.isfinite(price):
            continue
        unrealized += (price - entry) * qty_open
    return unrealized


def _frozen_live_mark(marks) -> float:
    # order_loop._compute_mtm 합산부: skip None/non-finite, sum (price - entry)*qty_open
    # (price>0 필터=live has_finite_price 는 어댑터 잔류 → 합산부는 양측 동일)
    unrealized = 0.0
    for price, entry, qty_open in marks:
        if price is None or not math.isfinite(price):
            continue
        unrealized += (price - entry) * qty_open
    return unrealized


def _frozen_shadow_danger(last, stop, psr, prox) -> bool:
    # shadow.consider_stale danger 술어(staleness 래퍼 제외)
    return (
        last is not None
        and math.isfinite(last)
        and stop < last <= stop + prox * psr
    )


def _frozen_live_danger(last, stop, psr, prox) -> bool:
    # order_loop._stale_protection danger 술어
    return (
        last is not None
        and stop < last <= stop + prox * psr
    )


# ── 3자 동등: old_shadow == old_live == new_common ───────────────────────────
@pytest.mark.parametrize("val", _SCALARS)
@pytest.mark.parametrize("limit", _LIMITS)
def test_daily_loss_three_way_equal(val: float, limit: float) -> None:
    old_s = _frozen_shadow_daily(val, limit)
    old_l = _frozen_live_daily(val, limit)
    new_c = pg.daily_loss_breached(val, limit)
    assert old_s == old_l, f"old_shadow != old_live @ {val},{limit}"
    assert old_s == new_c


@pytest.mark.parametrize("val", _SCALARS)
@pytest.mark.parametrize("limit", _LIMITS)
def test_cumulative_drawdown_three_way_equal(val: float, limit: float) -> None:
    old_s = _frozen_shadow_dd(val, limit)
    old_l = _frozen_live_dd(val, limit)
    new_c = pg.cumulative_drawdown_breached(val, limit)
    assert old_s == old_l, f"old_shadow != old_live @ {val},{limit}"
    assert old_s == new_c


@pytest.mark.parametrize("val", _SCALARS)
@pytest.mark.parametrize("limit", _LIMITS)
def test_gross_exposure_three_way_equal(val: float, limit: float) -> None:
    old_s = _frozen_shadow_gross(val, limit)
    old_l = _frozen_live_gross(val, limit)
    new_c = pg.gross_exposure_breached(val, limit)
    assert old_s == old_l, f"old_shadow != old_live @ {val},{limit}"
    assert old_s == new_c


@pytest.mark.parametrize("val", _SCALARS)
@pytest.mark.parametrize("limit", _LIMITS)
def test_portfolio_heat_three_way_equal(val: float, limit: float) -> None:
    old_s = _frozen_shadow_heat(val, limit)
    old_l = _frozen_live_heat(val, limit)
    new_c = pg.portfolio_heat_breached(val, limit)
    assert old_s == old_l, f"old_shadow != old_live @ {val},{limit}"
    assert old_s == new_c


@pytest.mark.parametrize("count", _COUNTS)
@pytest.mark.parametrize("limit", _COUNTS)
def test_max_positions_three_way_equal(count: int, limit: int) -> None:
    old_s = _frozen_shadow_maxpos(count, limit)
    old_l = _frozen_live_maxpos(count, limit)
    new_c = pg.max_positions_reached(count, limit)
    assert old_s == old_l
    assert old_s == new_c


@pytest.mark.parametrize("price", _PRICES)
@pytest.mark.parametrize("entry", _ENTRIES)
@pytest.mark.parametrize("qty", _QTYS)
def test_unrealized_mark_three_way_equal(price, entry: float, qty: int) -> None:
    marks = [(price, entry, qty)]
    old_s = _frozen_shadow_mark(marks)
    old_l = _frozen_live_mark(marks)
    new_c = pg.unrealized_mark_krw(marks)
    assert _eq(old_s, old_l), f"old_shadow != old_live @ {price},{entry},{qty}"
    assert _eq(old_s, new_c)


def test_unrealized_mark_multi_position_sum() -> None:
    marks = [
        (72000.0, 70000.0, 10),   # +20000
        (None, 100.0, 5),         # skip
        (_NAN, 100.0, 5),         # skip
        (69000.0, 70000.0, 10),   # -10000
    ]
    old_s = _frozen_shadow_mark(marks)
    old_l = _frozen_live_mark(marks)
    new_c = pg.unrealized_mark_krw(marks)
    assert new_c == 10000.0
    assert old_s == old_l == new_c


@pytest.mark.parametrize("last", _PRICES)
@pytest.mark.parametrize("stop", _STOPS)
@pytest.mark.parametrize("psr", _PSR)
@pytest.mark.parametrize("prox", _PROX)
def test_stale_danger_three_way_equal(last, stop: float, psr: float, prox: float) -> None:
    old_s = _frozen_shadow_danger(last, stop, psr, prox)
    old_l = _frozen_live_danger(last, stop, psr, prox)
    new_c = pg.stale_danger_zone(last, stop, psr, prox)
    assert old_s == old_l, f"old_shadow != old_live @ {last},{stop},{psr},{prox}"
    assert old_s == new_c


@pytest.mark.parametrize("flag", ["low_liquidity", "disclosure_block"])
def test_risk_flag_blocked(flag: str) -> None:
    assert pg.risk_flag_blocked([flag], flag) is True
    assert pg.risk_flag_blocked(["other"], flag) is False
    assert pg.risk_flag_blocked([], flag) is False
    assert pg.risk_flag_blocked({flag, "other"}, flag) is True
